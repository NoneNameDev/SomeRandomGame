//! Built-in D3D12 Compute Motion-Vector Multi-Frame Generation (2x / 3x / 4x).
//!
//! Runs on any D3D12 GPU (including RTX 20/30, AMD, Intel) with no external
//! vendor DLLs, using the title's own motion vectors, depth buffer, and
//! hudless colour frames. UI planes are composited over every generated frame
//! separately by `dlssfg::Presenting`, preventing HUD ghosting.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{PCSTR, s};

use crate::host::Host;

const SOURCE: &str = r#"
Texture2D<float4> prev_pic : register(t0);
Texture2D<float4> curr_pic : register(t1);
Texture2D<float2> motion   : register(t2);
Texture2D<float>  depth    : register(t3);
RWTexture2D<float4> out_pic : register(u0);
SamplerState lin_clamp : register(s0);

cbuffer Params : register(b0) {
    uint  width;
    uint  height;
    float mv_uv_scale_x;
    float mv_uv_scale_y;
    float t;
    uint  depth_inverted;
    uint  reset;
    float mv_texel_x;
    float mv_texel_y;
    float mv_subrect_x;
    float mv_subrect_y;
    float depth_subrect_x;
    float depth_subrect_y;
    float depth_texel_x;
    float depth_texel_y;
    uint  _pad;
};

// The motion at `at` of the current frame, in UV of the picture: from a pixel to where
// what it shows was in the previous frame.
float2 mv_at(float2 at) {
    float2 dim = float2(mv_subrect_x / mv_texel_x, mv_subrect_y / mv_texel_y);
    int2 hi = int2(max(floor(dim) - 1.0, float2(0.0, 0.0)));
    int2 c = clamp(int2(at * dim), int2(0, 0), hi);
    return motion.Load(int3(c, 0)) * float2(mv_uv_scale_x, mv_uv_scale_y);
}

// How near the current frame's surface at `at` is: larger is nearer, and about in
// proportion to one over its distance.
float near_at(float2 at) {
    float2 dim = float2(depth_subrect_x / depth_texel_x, depth_subrect_y / depth_texel_y);
    int2 hi = int2(max(floor(dim) - 1.0, float2(0.0, 0.0)));
    int2 c = clamp(int2(at * dim), int2(0, 0), hi);
    float d = depth.Load(int3(c, 0));
    return depth_inverted != 0 ? d : 1.0 - d;
}

// Where the search looks for a nearer surface that passes over a pixel, in pixels of the
// picture: three rings of eight, each turned against the one before.
static const float2 RING[24] = {
    float2( 10.0,   0.0), float2(  7.1,   7.1), float2(  0.0,  10.0), float2( -7.1,   7.1),
    float2(-10.0,   0.0), float2( -7.1,  -7.1), float2(  0.0, -10.0), float2(  7.1,  -7.1),
    float2( 25.9,  10.7), float2( 10.7,  25.9), float2(-10.7,  25.9), float2(-25.9,  10.7),
    float2(-25.9, -10.7), float2(-10.7, -25.9), float2( 10.7, -25.9), float2( 25.9, -10.7),
    float2( 56.0,   0.0), float2( 39.6,  39.6), float2(  0.0,  56.0), float2(-39.6,  39.6),
    float2(-56.0,   0.0), float2(-39.6, -39.6), float2(  0.0, -56.0), float2( 39.6, -39.6)
};

[numthreads(16, 16, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= width || tid.y >= height) return;

    float2 size = float2(float(width), float(height));
    float2 inv_size = 1.0 / size;
    float2 uv = (float2(tid.xy) + 0.5) * inv_size;

    if (reset != 0) {
        out_pic[tid.xy] = curr_pic.SampleLevel(lin_clamp, uv, 0);
        return;
    }

    // The picture at time t between the previous frame (0) and the current one (1). What a
    // pixel shows then is a surface with some motion m: the current frame has it at
    // uv - m (1 - t), the previous one at uv + m t. The vectors are the current frame's, so m
    // is known only where the current frame shows that surface.
    float2 m0 = mv_at(uv);

    // Extreme outlier vectors (> 20% of the screen): the nearer frame as it is.
    if (!all(isfinite(m0)) || length(m0) > 0.20) {
        out_pic[tid.xy] = (t < 0.5)
            ? prev_pic.SampleLevel(lin_clamp, uv, 0)
            : curr_pic.SampleLevel(lin_clamp, uv, 0);
        return;
    }

    float back = 1.0 - t;
    float2 m = m0;
    // Whether the current frame shows the surface seen here at t (else it is behind
    // another there, and only the previous frame has it).
    bool from_curr = true;

    // The first guess: the surface at this pixel now. It is the one seen here at t only if
    // the place it would have come from holds it too (the same motion there).
    float2 p0 = uv - m0 * back;
    float2 m1 = mv_at(p0);
    if (!all(isfinite(m1))) m1 = m0;
    bool own = length((m1 - m0) * size) <= 0.75 + 0.15 * length(m0 * size);
    if (!own) {
        // Two surfaces meet here: this pixel's (m0) and the one at p0 (m1).
        if (near_at(p0) > near_at(uv)) {
            // The other is in front and covers, in the current frame, the part of this
            // surface that is seen here at t: the previous frame still shows it.
            m = m0;
        } else {
            // This surface is in front and has not come this far at t: what is behind it
            // shows, where the previous frame has it.
            m = m1;
        }
        from_curr = false;
    }

    float2 uv_prev = uv + m * t;
    float2 uv_curr = uv - m * back;
    bool in_prev = all(uv_prev >= 0.0) && all(uv_prev <= 1.0);
    bool in_curr = all(uv_curr >= 0.0) && all(uv_curr <= 1.0);
    float4 c_prev = prev_pic.SampleLevel(lin_clamp, saturate(uv_prev), 0);
    float4 c_curr = curr_pic.SampleLevel(lin_clamp, saturate(uv_curr), 0);

    if (!from_curr) {
        float4 only = in_prev ? c_prev : curr_pic.SampleLevel(lin_clamp, uv, 0);
        only.a = 1.0;
        out_pic[tid.xy] = only;
        return;
    }

    float diff = length(c_curr.rgb - c_prev.rgb);

    // The two frames disagree about this surface: a nearer one may have passed over this
    // pixel between them (the strip a moving object leaves, where blending the frames shows
    // it twice). It is looked for around the pixel: a surface with another motion whose
    // place in the current frame, were it here at t, holds that motion and is nearer.
    if (in_prev && in_curr && diff > 0.04) {
        float best = near_at(uv_curr) * 1.08 + 1e-5;
        float2 found = m;
        bool any_found = false;
        [loop] for (uint i = 0; i < 24; i++) {
            float2 mq = mv_at(uv + RING[i] * inv_size);
            if (!all(isfinite(mq)) || length(mq) > 0.20) continue;
            if (length((mq - m) * size) < 1.0) continue;
            float2 p = uv - mq * back;
            if (any(p < 0.0) || any(p > 1.0)) continue;
            float2 mp = mv_at(p);
            if (!all(isfinite(mp))) continue;
            if (length((mp - mq) * size) > 0.75 + 0.15 * length(mq * size)) continue;
            float k = near_at(p);
            if (k > best) {
                best = k;
                found = mq;
                any_found = true;
            }
        }
        if (any_found) {
            m = found;
            uv_prev = uv + m * t;
            uv_curr = uv - m * back;
            in_prev = all(uv_prev >= 0.0) && all(uv_prev <= 1.0);
            in_curr = all(uv_curr >= 0.0) && all(uv_curr <= 1.0);
            c_prev = prev_pic.SampleLevel(lin_clamp, saturate(uv_prev), 0);
            c_curr = curr_pic.SampleLevel(lin_clamp, saturate(uv_curr), 0);
            diff = length(c_curr.rgb - c_prev.rgb);
        }
    }

    // The current frame shows this surface, so its sample is the surface; the previous
    // frame's is too unless something covered it there. Where they agree they are blended
    // by time; where they do not, the current frame's stands. The band is narrow: an object
    // that left this pixel and differs little from what is behind it (skin over a road at
    // dusk) otherwise stays as a pale copy.
    float w = lerp(t, 1.0, smoothstep(0.02, 0.06, diff));
    if (!in_prev) w = 1.0;
    else if (!in_curr) w = 0.0;

    float4 result = lerp(c_prev, c_curr, w);
    result.a = 1.0;
    out_pic[tid.xy] = result;
}
"#;

/// Descriptor ring: 64 dispatches in flight, 5 descriptors each (4 SRV + 1 UAV).
const SLOTS_PER_DISPATCH: u32 = 5;
const RING_DISPATCHES: u32 = 64;
const TOTAL_SLOTS: u32 = SLOTS_PER_DISPATCH * RING_DISPATCHES;

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: D3D12 device objects are free-threaded.
unsafe impl Send for Pass {}
unsafe impl Sync for Pass {}

/// [`SOURCE`] compiled, or the compiler's messages.
fn compiled() -> Result<ID3DBlob, String> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: static HLSL source and entry point strings.
    let compiled = unsafe {
        D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            PCSTR::null(),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        let msg = errors
            .map(|b| unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()))
                    .into_owned()
            })
            .unwrap_or_default();
        return Err(format!("mfg shader compile failed ({e}): {msg}"));
    }
    code.ok_or_else(|| "mfg shader compile returned no bytecode".to_owned())
}

impl Pass {
    fn new(device: &ID3D12Device) -> Result<Self, String> {
        let code = compiled()?;

        let srv_range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 4,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let uav_range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 16,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &srv_range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &uav_range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let rs_desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let mut sig_blob: Option<ID3DBlob> = None;
        let mut sig_err: Option<ID3DBlob> = None;
        // SAFETY: valid root signature descriptor.
        let root: ID3D12RootSignature = unsafe {
            D3D12SerializeRootSignature(
                &rs_desc,
                D3D_ROOT_SIGNATURE_VERSION_1,
                &mut sig_blob,
                Some(&mut sig_err),
            )
            .map_err(|e| format!("mfg root signature serialize failed ({e})"))?;
            let blob = sig_blob.ok_or_else(|| "mfg root signature blob missing".to_owned())?;
            device
                .CreateRootSignature(
                    0,
                    std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()),
                )
                .map_err(|e| format!("mfg CreateRootSignature failed ({e})"))?
        };
        // SAFETY: compiled DXBC/DXIL bytecode and live root signature.
        let pso: ID3D12PipelineState = unsafe {
            let bytes = std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
            device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: bytes.as_ptr().cast(),
                        BytecodeLength: bytes.len(),
                    },
                    ..Default::default()
                })
                .map_err(|e| format!("mfg CreateComputePipelineState failed ({e})"))?
        };
        // SAFETY: standard shader-visible CBV/SRV/UAV descriptor heap.
        let (views, cpu, gpu, step) = unsafe {
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: TOTAL_SLOTS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| format!("mfg CreateDescriptorHeap failed ({e})"))?;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let gpu = heap.GetGPUDescriptorHandleForHeapStart().ptr;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            (heap, cpu, gpu, step)
        };
        Ok(Self {
            views,
            cpu,
            gpu,
            step,
            next: AtomicU32::new(0),
            root,
            pso,
        })
    }
}

fn pass(device: &ID3D12Device) -> Result<&'static Pass, String> {
    static PASS: OnceLock<Result<Pass, String>> = OnceLock::new();
    match PASS.get_or_init(|| Pass::new(device)) {
        Ok(p) => Ok(p),
        Err(e) => Err(e.clone()),
    }
}

fn depth_srv_format(fmt: DXGI_FORMAT) -> DXGI_FORMAT {
    match fmt {
        DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_R24G8_TYPELESS => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT | DXGI_FORMAT_R32G8X24_TYPELESS => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS => DXGI_FORMAT_R16_UNORM,
        other => other,
    }
}

fn uav_format(fmt: DXGI_FORMAT) -> DXGI_FORMAT {
    match fmt {
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => DXGI_FORMAT_B8G8R8A8_UNORM,
        other => other,
    }
}

fn create_srv_2d(
    device: &ID3D12Device,
    res: &ID3D12Resource,
    format: DXGI_FORMAT,
    cpu: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                PlaneSlice: 0,
                ResourceMinLODClamp: 0.0,
            },
        },
    };
    // SAFETY: valid device, live 2D resource, and valid descriptor slot.
    unsafe { device.CreateShaderResourceView(res, Some(&desc), cpu) };
}

/// Generates `outputs.len()` intermediate frames between `prev_pic` (t = 0)
/// and `curr_pic` (t = 1) using the title's motion vectors and depth buffer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn generate(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    prev_pic: &ID3D12Resource,
    curr_pic: &ID3D12Resource,
    motion: &ID3D12Resource,
    depth: &ID3D12Resource,
    outputs: &[ID3D12Resource],
    size: [u32; 2],
    format: DXGI_FORMAT,
    render: [u32; 2],
    vectors_scale: [f32; 2],
    vectors_at_output: bool,
    depth_inverted: bool,
    reset: bool,
) -> Result<(), String> {
    let p = pass(&host.device)?;
    let device = &host.device;
    let mv_desc = unsafe { motion.GetDesc() };
    let depth_desc = unsafe { depth.GetDesc() };
    let mv_fmt = mv_desc.Format;
    let depth_fmt = depth_srv_format(depth_desc.Format);
    let out_fmt = uav_format(format);

    let mv_w = if vectors_at_output { size[0] } else { render[0] }.max(1) as f32;
    let mv_h = if vectors_at_output { size[1] } else { render[1] }.max(1) as f32;
    let flip = {
        static FLIP: OnceLock<f32> = OnceLock::new();
        *FLIP.get_or_init(|| {
            if std::env::var_os("LARP_MFG_FLIP_MV").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("on")) {
                -1.0
            } else {
                1.0
            }
        })
    };
    let sx = if vectors_scale[0] == 0.0 { 1.0 } else { vectors_scale[0] };
    let sy = if vectors_scale[1] == 0.0 { 1.0 } else { vectors_scale[1] };
    let mv_uv_scale_x = flip * sx / mv_w;
    let mv_uv_scale_y = flip * sy / mv_h;
    let mv_tex_w = mv_desc.Width.max(1) as f32;
    let mv_tex_h = mv_desc.Height.max(1) as f32;
    let depth_tex_w = depth_desc.Width.max(1) as f32;
    let depth_tex_h = depth_desc.Height.max(1) as f32;
    let mv_texel_x = 1.0 / mv_tex_w;
    let mv_texel_y = 1.0 / mv_tex_h;
    let depth_texel_x = 1.0 / depth_tex_w;
    let depth_texel_y = 1.0 / depth_tex_h;
    let mv_subrect_x = (mv_w / mv_tex_w).clamp(0.01, 1.0);
    let mv_subrect_y = (mv_h / mv_tex_h).clamp(0.01, 1.0);
    let depth_subrect_x = ((render[0].max(1) as f32) / depth_tex_w).clamp(0.01, 1.0);
    let depth_subrect_y = ((render[1].max(1) as f32) / depth_tex_h).clamp(0.01, 1.0);

    {
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(
                picture = format_args!("{}x{}", size[0], size[1]),
                render = format_args!("{}x{}", render[0], render[1]),
                mv_tex = format_args!("{}x{} fmt={}", mv_desc.Width, mv_desc.Height, mv_fmt.0),
                depth_tex = format_args!("{}x{} fmt={}", depth_desc.Width, depth_desc.Height, depth_fmt.0),
                mv_scale = format_args!("{sx} {sy}"),
                mv_subrect = format_args!("{mv_subrect_x:.3}x{mv_subrect_y:.3}"),
                depth_subrect = format_args!("{depth_subrect_x:.3}x{depth_subrect_y:.3}"),
                depth_inverted,
                vectors_at_output,
                "MFG frame generation: first dispatch"
            );
        }
    }

    let each = outputs.len() as u32;
    // SAFETY: open command list, valid descriptors and resources in SRV/UAV states.
    unsafe {
        list.SetDescriptorHeaps(&[Some(p.views.clone())]);
        list.SetComputeRootSignature(&p.root);
        list.SetPipelineState(&p.pso);

        for (k, out_res) in outputs.iter().enumerate() {
            let slot_base = (p.next.fetch_add(1, Ordering::Relaxed) % RING_DISPATCHES) * SLOTS_PER_DISPATCH;
            let cpu_at = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: p.cpu + ((slot_base + i) as usize) * (p.step as usize),
            };
            let gpu_at = |i: u32| D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: p.gpu + u64::from(slot_base + i) * u64::from(p.step),
            };

            create_srv_2d(device, prev_pic, out_fmt, cpu_at(0));
            create_srv_2d(device, curr_pic, out_fmt, cpu_at(1));
            create_srv_2d(device, motion, mv_fmt, cpu_at(2));
            create_srv_2d(device, depth, depth_fmt, cpu_at(3));

            let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: out_fmt,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 },
                },
            };
            device.CreateUnorderedAccessView(out_res, None, Some(&uav_desc), cpu_at(4));

            let t = (k as f32 + 1.0) / (each as f32 + 1.0);
            let constants: [u32; 16] = [
                size[0],
                size[1],
                mv_uv_scale_x.to_bits(),
                mv_uv_scale_y.to_bits(),
                t.to_bits(),
                u32::from(depth_inverted),
                u32::from(reset),
                mv_texel_x.to_bits(),
                mv_texel_y.to_bits(),
                mv_subrect_x.to_bits(),
                mv_subrect_y.to_bits(),
                depth_subrect_x.to_bits(),
                depth_subrect_y.to_bits(),
                depth_texel_x.to_bits(),
                depth_texel_y.to_bits(),
                0,
            ];
            list.SetComputeRoot32BitConstants(0, 16, constants.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(1, gpu_at(0));
            list.SetComputeRootDescriptorTable(2, gpu_at(4));
            list.Dispatch(size[0].div_ceil(16), size[1].div_ceil(16), 1);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_interpolation_shader_compiles() {
        let code = super::compiled().unwrap_or_else(|e| panic!("{e}"));
        // SAFETY: a live blob.
        assert!(unsafe { code.GetBufferSize() } > 0);
    }
}
