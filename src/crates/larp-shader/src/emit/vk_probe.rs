//! Live Vulkan 1.3 GPU capability probe and SPIR-V pipeline compile benchmark.
//!
//! Dynamically loads `vulkan-1.dll` (zero external crate dependencies) and:
//! 1. Reports the host GPU, driver version, Vulkan API version, and exact
//!    support for the extensions needed for a Vulkan 1.3 backend
//!    (`VK_EXT_graphics_pipeline_library`, `VK_EXT_shader_object`,
//!    `VK_EXT_descriptor_buffer`, `VK_KHR_buffer_device_address`,
//!    `VK_KHR_subgroup_size_control`, `VK_KHR_ray_query`, `VK_EXT_mesh_shader`, etc.).
//! 2. Compiles a batch of distinct SPIR-V 1.6 compute shaders cold (into a
//!    `VkPipelineCache`) and warm (from serialized cache data), reporting real
//!    wall-clock compile times on the host GPU.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use super::spirv;

type VkResult = i32;
type VkInstance = *mut c_void;
type VkPhysicalDevice = *mut c_void;
type VkDevice = *mut c_void;
type VkShaderModule = u64;
type VkPipelineCache = u64;
type VkDescriptorSetLayout = u64;
type VkPipelineLayout = u64;
type VkPipeline = u64;

const VK_SUCCESS: VkResult = 0;
const VK_API_VERSION_1_3: u32 = (1 << 22) | (3 << 12);

const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: u32 = 3;
const VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO: u32 = 16;
const VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO: u32 = 17;
const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
const VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
const VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: u32 = 32;

const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER: u32 = 7;
const VK_SHADER_STAGE_COMPUTE_BIT: u32 = 0x0000_0020;

#[repr(C)]
struct VkApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_application_info: *const VkApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
}

#[repr(C)]
struct VkPhysicalDeviceProperties {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: u32,
    device_name: [c_char; 256],
    pipeline_cache_uuid: [u8; 16],
    _limits_and_sparse: [u8; 560],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkExtensionProperties {
    extension_name: [c_char; 256],
    spec_version: u32,
}

#[repr(C)]
struct VkDeviceQueueCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
    queue_count: u32,
    p_queue_priorities: *const f32,
}

#[repr(C)]
struct VkDeviceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_create_info_count: u32,
    p_queue_create_infos: *const VkDeviceQueueCreateInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
    p_enabled_features: *const c_void,
}

#[repr(C)]
struct VkDescriptorSetLayoutBinding {
    binding: u32,
    descriptor_type: u32,
    descriptor_count: u32,
    stage_flags: u32,
    p_immutable_samplers: *const u64,
}

#[repr(C)]
struct VkDescriptorSetLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    binding_count: u32,
    p_bindings: *const VkDescriptorSetLayoutBinding,
}

#[repr(C)]
struct VkPipelineLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    set_layout_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
    push_constant_range_count: u32,
    p_push_constant_ranges: *const c_void,
}

#[repr(C)]
struct VkPipelineCacheCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    initial_data_size: usize,
    p_initial_data: *const c_void,
}

#[repr(C)]
struct VkShaderModuleCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    code_size: usize,
    p_code: *const u32,
}

#[repr(C)]
struct VkPipelineShaderStageCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: u32,
    module: VkShaderModule,
    p_name: *const c_char,
    p_specialization_info: *const c_void,
}

#[repr(C)]
struct VkComputePipelineCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: VkPipelineShaderStageCreateInfo,
    layout: VkPipelineLayout,
    base_pipeline_handle: VkPipeline,
    base_pipeline_index: i32,
}

type PfnGetInstanceProcAddr = unsafe extern "system" fn(VkInstance, *const c_char) -> *const c_void;

/// Key Vulkan 1.3 extensions relevant to replacing monolithic D3D12 PSOs.
const PROBE_EXTENSIONS: &[(&str, &str)] = &[
    ("VK_EXT_graphics_pipeline_library", "Eliminates 100k monolithic PSO explosion (GPL)"),
    ("VK_EXT_shader_object", "Bindable shader objects without PSO linking"),
    ("VK_EXT_descriptor_buffer", "Direct GPU-memory descriptors"),
    ("VK_EXT_descriptor_indexing", "Bindless descriptor arrays (fallback)"),
    ("VK_KHR_buffer_device_address", "64-bit GPU buffer pointers (BDA)"),
    ("VK_KHR_dynamic_rendering", "RenderPass-free dynamic rendering"),
    ("VK_KHR_synchronization2", "Enhanced D3D12-style pipeline barriers"),
    ("VK_KHR_timeline_semaphore", "D3D12-style timeline fences"),
    ("VK_KHR_subgroup_size_control", "Native Wave32/Wave64 subgroup control"),
    ("VK_KHR_ray_query", "Inline ray tracing queries"),
    ("VK_EXT_mesh_shader", "Native mesh/task shaders"),
    ("VK_EXT_extended_dynamic_state3", "Dynamic blend/raster/depth state for GPL"),
];

/// Runs the Vulkan 1.3 GPU extension probe and SPIR-V compute pipeline compile
/// benchmark, returning a formatted human-readable report.
pub fn run_probe(shader_count: u32, alu_ops: u32) -> Result<String, String> {
    use std::fmt::Write;
    let mut out = String::new();

    // SAFETY: Plain Win32 DLL loading + standard Vulkan 1.3 C ABI calls.
    unsafe {
        let dll: Vec<u16> = "vulkan-1.dll\0".encode_utf16().collect();
        let module = LoadLibraryW(dll.as_ptr());
        if module.is_null() {
            return Err("failed to load vulkan-1.dll".into());
        }
        let get_proc_raw = GetProcAddress(module, c"vkGetInstanceProcAddr".as_ptr().cast())
            .ok_or("vulkan-1.dll lacks vkGetInstanceProcAddr")?;
        let get_proc: PfnGetInstanceProcAddr = std::mem::transmute(get_proc_raw);

        macro_rules! load_fn {
            ($inst:expr, $name:literal, $ty:ty) => {{
                let p = get_proc($inst, concat!($name, "\0").as_ptr().cast());
                if p.is_null() {
                    return Err(format!("missing Vulkan function {}", $name));
                }
                std::mem::transmute::<*const c_void, $ty>(p)
            }};
        }

        let create_instance = load_fn!(
            null_mut(),
            "vkCreateInstance",
            unsafe extern "system" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> VkResult
        );

        let app = VkApplicationInfo {
            s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
            p_next: null(),
            p_application_name: c"larp-vk-probe".as_ptr(),
            application_version: 1,
            p_engine_name: c"larp".as_ptr(),
            engine_version: 1,
            api_version: VK_API_VERSION_1_3,
        };
        let inst_ci = VkInstanceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
            p_next: null(),
            flags: 0,
            p_application_info: &app,
            enabled_layer_count: 0,
            pp_enabled_layer_names: null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: null(),
        };
        let mut instance: VkInstance = null_mut();
        let res = create_instance(&inst_ci, null(), &mut instance);
        if res != VK_SUCCESS || instance.is_null() {
            return Err(format!("vkCreateInstance failed: {res}"));
        }

        let destroy_instance = load_fn!(
            instance,
            "vkDestroyInstance",
            unsafe extern "system" fn(VkInstance, *const c_void)
        );
        let enum_phys = load_fn!(
            instance,
            "vkEnumeratePhysicalDevices",
            unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult
        );
        let get_props = load_fn!(
            instance,
            "vkGetPhysicalDeviceProperties",
            unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties)
        );
        let enum_exts = load_fn!(
            instance,
            "vkEnumerateDeviceExtensionProperties",
            unsafe extern "system" fn(
                VkPhysicalDevice,
                *const c_char,
                *mut u32,
                *mut VkExtensionProperties,
            ) -> VkResult
        );
        let create_device = load_fn!(
            instance,
            "vkCreateDevice",
            unsafe extern "system" fn(
                VkPhysicalDevice,
                *const VkDeviceCreateInfo,
                *const c_void,
                *mut VkDevice,
            ) -> VkResult
        );
        let destroy_device = load_fn!(
            instance,
            "vkDestroyDevice",
            unsafe extern "system" fn(VkDevice, *const c_void)
        );
        let create_dsl = load_fn!(
            instance,
            "vkCreateDescriptorSetLayout",
            unsafe extern "system" fn(
                VkDevice,
                *const VkDescriptorSetLayoutCreateInfo,
                *const c_void,
                *mut VkDescriptorSetLayout,
            ) -> VkResult
        );
        let destroy_dsl = load_fn!(
            instance,
            "vkDestroyDescriptorSetLayout",
            unsafe extern "system" fn(VkDevice, VkDescriptorSetLayout, *const c_void)
        );
        let create_pl = load_fn!(
            instance,
            "vkCreatePipelineLayout",
            unsafe extern "system" fn(
                VkDevice,
                *const VkPipelineLayoutCreateInfo,
                *const c_void,
                *mut VkPipelineLayout,
            ) -> VkResult
        );
        let destroy_pl = load_fn!(
            instance,
            "vkDestroyPipelineLayout",
            unsafe extern "system" fn(VkDevice, VkPipelineLayout, *const c_void)
        );
        let create_cache = load_fn!(
            instance,
            "vkCreatePipelineCache",
            unsafe extern "system" fn(
                VkDevice,
                *const VkPipelineCacheCreateInfo,
                *const c_void,
                *mut VkPipelineCache,
            ) -> VkResult
        );
        let get_cache_data = load_fn!(
            instance,
            "vkGetPipelineCacheData",
            unsafe extern "system" fn(VkDevice, VkPipelineCache, *mut usize, *mut c_void) -> VkResult
        );
        let destroy_cache = load_fn!(
            instance,
            "vkDestroyPipelineCache",
            unsafe extern "system" fn(VkDevice, VkPipelineCache, *const c_void)
        );
        let create_sm = load_fn!(
            instance,
            "vkCreateShaderModule",
            unsafe extern "system" fn(
                VkDevice,
                *const VkShaderModuleCreateInfo,
                *const c_void,
                *mut VkShaderModule,
            ) -> VkResult
        );
        let destroy_sm = load_fn!(
            instance,
            "vkDestroyShaderModule",
            unsafe extern "system" fn(VkDevice, VkShaderModule, *const c_void)
        );
        let create_cp = load_fn!(
            instance,
            "vkCreateComputePipelines",
            unsafe extern "system" fn(
                VkDevice,
                VkPipelineCache,
                u32,
                *const VkComputePipelineCreateInfo,
                *const c_void,
                *mut VkPipeline,
            ) -> VkResult
        );
        let destroy_pipe = load_fn!(
            instance,
            "vkDestroyPipeline",
            unsafe extern "system" fn(VkDevice, VkPipeline, *const c_void)
        );

        let mut dev_count = 0u32;
        enum_phys(instance, &mut dev_count, null_mut());
        if dev_count == 0 {
            destroy_instance(instance, null());
            return Err("no Vulkan physical devices found".into());
        }
        let mut devs = vec![null_mut(); dev_count as usize];
        enum_phys(instance, &mut dev_count, devs.as_mut_ptr());

        // Prefer discrete GPU (device_type == 2).
        let mut chosen = devs[0];
        let mut chosen_props: VkPhysicalDeviceProperties = std::mem::zeroed();
        get_props(chosen, &mut chosen_props);
        for &d in &devs {
            let mut p: VkPhysicalDeviceProperties = std::mem::zeroed();
            get_props(d, &mut p);
            if p.device_type == 2 {
                chosen = d;
                chosen_props = p;
                break;
            }
        }

        let gpu_name = CStr::from_ptr(chosen_props.device_name.as_ptr())
            .to_string_lossy()
            .into_owned();
        let api_maj = (chosen_props.api_version >> 22) & 0x7f;
        let api_min = (chosen_props.api_version >> 12) & 0x3ff;
        let api_pat = chosen_props.api_version & 0xfff;
        let _ = writeln!(
            out,
            "GPU: {gpu_name} (vendor={:#06x}, device={:#06x}, Vulkan {api_maj}.{api_min}.{api_pat}, driver={:#x})",
            chosen_props.vendor_id, chosen_props.device_id, chosen_props.driver_version
        );

        // Enumerate device extensions.
        let mut ext_count = 0u32;
        enum_exts(chosen, null(), &mut ext_count, null_mut());
        let mut exts = vec![std::mem::zeroed::<VkExtensionProperties>(); ext_count as usize];
        enum_exts(chosen, null(), &mut ext_count, exts.as_mut_ptr());
        let supported: std::collections::HashSet<String> = exts
            .iter()
            .map(|e| CStr::from_ptr(e.extension_name.as_ptr()).to_string_lossy().into_owned())
            .collect();

        let _ = writeln!(out, "\nKey Vulkan 1.3 Extensions ({} total supported):", supported.len());
        for &(ext, desc) in PROBE_EXTENSIONS {
            let mark = if supported.contains(ext) { "YES" } else { "NO " };
            let _ = writeln!(out, "  [{mark}] {ext:<36} - {desc}");
        }

        // Create minimal VkDevice for live SPIR-V pipeline compile benchmark.
        let prio = 1.0f32;
        let qci = VkDeviceQueueCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
            p_next: null(),
            flags: 0,
            queue_family_index: 0,
            queue_count: 1,
            p_queue_priorities: &prio,
        };
        let dci = VkDeviceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
            p_next: null(),
            flags: 0,
            queue_create_info_count: 1,
            p_queue_create_infos: &qci,
            enabled_layer_count: 0,
            pp_enabled_layer_names: null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: null(),
            p_enabled_features: null(),
        };
        let mut device: VkDevice = null_mut();
        let res = create_device(chosen, &dci, null(), &mut device);
        if res != VK_SUCCESS || device.is_null() {
            destroy_instance(instance, null());
            return Err(format!("vkCreateDevice failed: {res}"));
        }

        let binding = VkDescriptorSetLayoutBinding {
            binding: 0,
            descriptor_type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            descriptor_count: 1,
            stage_flags: VK_SHADER_STAGE_COMPUTE_BIT,
            p_immutable_samplers: null(),
        };
        let dsl_ci = VkDescriptorSetLayoutCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
            p_next: null(),
            flags: 0,
            binding_count: 1,
            p_bindings: &binding,
        };
        let mut dsl: VkDescriptorSetLayout = 0;
        let _ = create_dsl(device, &dsl_ci, null(), &mut dsl);

        let pl_ci = VkPipelineLayoutCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
            p_next: null(),
            flags: 0,
            set_layout_count: 1,
            p_set_layouts: &dsl,
            push_constant_range_count: 0,
            p_push_constant_ranges: null(),
        };
        let mut pl: VkPipelineLayout = 0;
        let _ = create_pl(device, &pl_ci, null(), &mut pl);

        // Step 1: Emit SPIR-V 1.6 shaders on CPU.
        let t_emit = Instant::now();
        let spirvs: Vec<Vec<u32>> = (0..shader_count)
            .map(|i| spirv::emit_benchmark_compute(i + 1, alu_ops))
            .collect();
        let emit_us = t_emit.elapsed().as_secs_f64() * 1e6;
        let avg_bytes = spirvs.first().map_or(0, |s| s.len() * 4);

        // Step 2: Cold compile into an empty VkPipelineCache.
        let cache_ci = VkPipelineCacheCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO,
            p_next: null(),
            flags: 0,
            initial_data_size: 0,
            p_initial_data: null(),
        };
        let mut cold_cache: VkPipelineCache = 0;
        let _ = create_cache(device, &cache_ci, null(), &mut cold_cache);

        let t_cold = Instant::now();
        let mut cold_ok = 0u32;
        for words in &spirvs {
            let sm_ci = VkShaderModuleCreateInfo {
                s_type: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                p_next: null(),
                flags: 0,
                code_size: words.len() * 4,
                p_code: words.as_ptr(),
            };
            let mut sm: VkShaderModule = 0;
            if create_sm(device, &sm_ci, null(), &mut sm) != VK_SUCCESS {
                continue;
            }
            let cp_ci = VkComputePipelineCreateInfo {
                s_type: VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
                p_next: null(),
                flags: 0,
                stage: VkPipelineShaderStageCreateInfo {
                    s_type: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                    p_next: null(),
                    flags: 0,
                    stage: VK_SHADER_STAGE_COMPUTE_BIT,
                    module: sm,
                    p_name: c"main".as_ptr(),
                    p_specialization_info: null(),
                },
                layout: pl,
                base_pipeline_handle: 0,
                base_pipeline_index: -1,
            };
            let mut pipe: VkPipeline = 0;
            if create_cp(device, cold_cache, 1, &cp_ci, null(), &mut pipe) == VK_SUCCESS {
                cold_ok += 1;
                destroy_pipe(device, pipe, null());
            }
            destroy_sm(device, sm, null());
        }
        let cold_ms = t_cold.elapsed().as_secs_f64() * 1e3;

        // Serialize VkPipelineCache data.
        let mut blob_size = 0usize;
        let _ = get_cache_data(device, cold_cache, &mut blob_size, null_mut());
        let mut blob = vec![0u8; blob_size];
        if blob_size > 0 {
            let _ = get_cache_data(device, cold_cache, &mut blob_size, blob.as_mut_ptr().cast());
            blob.truncate(blob_size);
        }
        destroy_cache(device, cold_cache, null());

        // Step 3: Warm compile from serialized VkPipelineCache.
        let warm_ci = VkPipelineCacheCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO,
            p_next: null(),
            flags: 0,
            initial_data_size: blob.len(),
            p_initial_data: if blob.is_empty() { null() } else { blob.as_ptr().cast() },
        };
        let mut warm_cache: VkPipelineCache = 0;
        let _ = create_cache(device, &warm_ci, null(), &mut warm_cache);

        let t_warm = Instant::now();
        let mut warm_ok = 0u32;
        for words in &spirvs {
            let sm_ci = VkShaderModuleCreateInfo {
                s_type: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                p_next: null(),
                flags: 0,
                code_size: words.len() * 4,
                p_code: words.as_ptr(),
            };
            let mut sm: VkShaderModule = 0;
            if create_sm(device, &sm_ci, null(), &mut sm) != VK_SUCCESS {
                continue;
            }
            let cp_ci = VkComputePipelineCreateInfo {
                s_type: VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
                p_next: null(),
                flags: 0,
                stage: VkPipelineShaderStageCreateInfo {
                    s_type: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                    p_next: null(),
                    flags: 0,
                    stage: VK_SHADER_STAGE_COMPUTE_BIT,
                    module: sm,
                    p_name: c"main".as_ptr(),
                    p_specialization_info: null(),
                },
                layout: pl,
                base_pipeline_handle: 0,
                base_pipeline_index: -1,
            };
            let mut pipe: VkPipeline = 0;
            if create_cp(device, warm_cache, 1, &cp_ci, null(), &mut pipe) == VK_SUCCESS {
                warm_ok += 1;
                destroy_pipe(device, pipe, null());
            }
            destroy_sm(device, sm, null());
        }
        let warm_ms = t_warm.elapsed().as_secs_f64() * 1e3;

        destroy_cache(device, warm_cache, null());
        destroy_pl(device, pl, null());
        destroy_dsl(device, dsl, null());
        destroy_device(device, null());
        destroy_instance(instance, null());

        let _ = writeln!(
            out,
            "\nSPIR-V 1.6 Live Compute Compile Benchmark ({shader_count} distinct shaders, {alu_ops} ALU ops each, {avg_bytes} B/shader):"
        );
        let _ = writeln!(
            out,
            "  CPU SPIR-V emit : {:7.2} us total ({:.2} us/shader)",
            emit_us,
            emit_us / f64::from(shader_count.max(1))
        );
        let _ = writeln!(
            out,
            "  Cold VkPipeline : {:7.2} ms total ({:.3} ms/shader, {cold_ok}/{shader_count} ok)",
            cold_ms,
            cold_ms / f64::from(cold_ok.max(1))
        );
        let _ = writeln!(
            out,
            "  VkPipelineCache : {:7.1} KB serialized",
            blob.len() as f64 / 1024.0
        );
        let _ = writeln!(
            out,
            "  Warm VkPipeline : {:7.2} ms total ({:.3} ms/shader, {warm_ok}/{shader_count} ok)",
            warm_ms,
            warm_ms / f64::from(warm_ok.max(1))
        );
    }

    Ok(out)
}
