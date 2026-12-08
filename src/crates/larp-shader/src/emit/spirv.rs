//! Prototype SPIR-V 1.6 binary emitter.
//!
//! Emits spec-compliant SPIR-V 1.6 words directly in pure Rust with zero
//! external dependencies, following the canonical section order:
//! Capabilities -> MemoryModel -> EntryPoint -> ExecutionMode -> Decorations ->
//! Types/Constants/Globals -> Function definitions.
//!
//! Used by `vk_probe` to benchmark real Vulkan 1.3 shader module creation and
//! pipeline compilation (cold vs `VkPipelineCache` warm) on the host GPU, and
//! as the foundation for a future direct SSA-IR -> SPIR-V backend.

const SPIRV_MAGIC: u32 = 0x0723_0203;
/// SPIR-V 1.6 (Vulkan 1.3 native).
const SPIRV_VERSION_1_6: u32 = 0x0001_0600;
const GENERATOR_MAGIC: u32 = 0;

// Opcodes (SPIR-V 1.6 specification).
const OP_CAPABILITY: u16 = 17;
const OP_MEMORY_MODEL: u16 = 14;
const OP_ENTRY_POINT: u16 = 15;
const OP_EXECUTION_MODE: u16 = 16;
const OP_TYPE_VOID: u16 = 19;
const OP_TYPE_FUNCTION: u16 = 33;
const OP_TYPE_INT: u16 = 21;
const OP_TYPE_VECTOR: u16 = 23;
const OP_TYPE_RUNTIME_ARRAY: u16 = 29;
const OP_TYPE_STRUCT: u16 = 30;
const OP_TYPE_POINTER: u16 = 32;
const OP_CONSTANT: u16 = 43;
const OP_FUNCTION: u16 = 54;
const OP_FUNCTION_END: u16 = 56;
const OP_VARIABLE: u16 = 59;
const OP_LOAD: u16 = 61;
const OP_STORE: u16 = 62;
const OP_ACCESS_CHAIN: u16 = 65;
const OP_DECORATE: u16 = 71;
const OP_MEMBER_DECORATE: u16 = 72;
const OP_COMPOSITE_EXTRACT: u16 = 81;
const OP_IADD: u16 = 128;
const OP_IMUL: u16 = 132;
const OP_BITWISE_XOR: u16 = 200;
const OP_LABEL: u16 = 248;
const OP_RETURN: u16 = 253;

// Enumerants.
const CAP_SHADER: u32 = 1;
const ADDR_LOGICAL: u32 = 0;
const MEM_GLSL450: u32 = 1;
const EXEC_MODEL_GLCOMPUTE: u32 = 5;
const EXEC_MODE_LOCAL_SIZE: u32 = 17;
const STORAGE_INPUT: u32 = 1;
const STORAGE_STORAGE_BUFFER: u32 = 12;
const DEC_BLOCK: u32 = 2;
const DEC_ARRAY_STRIDE: u32 = 6;
const DEC_BUILTIN: u32 = 11;
const DEC_BINDING: u32 = 33;
const DEC_DESCRIPTOR_SET: u32 = 34;
const DEC_OFFSET: u32 = 35;
const BUILTIN_GLOBAL_INVOCATION_ID: u32 = 28;

/// Minimal section-ordered SPIR-V 1.6 builder.
pub struct SpirvBuilder {
    next_id: u32,
    caps: Vec<u32>,
    mem_model: Vec<u32>,
    entry_points: Vec<u32>,
    exec_modes: Vec<u32>,
    decorations: Vec<u32>,
    types_globals: Vec<u32>,
    functions: Vec<u32>,
}

impl SpirvBuilder {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            caps: Vec::new(),
            mem_model: Vec::new(),
            entry_points: Vec::new(),
            exec_modes: Vec::new(),
            decorations: Vec::new(),
            types_globals: Vec::new(),
            functions: Vec::new(),
        }
    }

    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn emit(buf: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
        let word_count = (1 + operands.len()) as u32;
        buf.push((word_count << 16) | u32::from(opcode));
        buf.extend_from_slice(operands);
    }

    fn encode_string(s: &str) -> Vec<u32> {
        let bytes = s.as_bytes();
        let mut words = Vec::with_capacity((bytes.len() + 4) / 4);
        let mut i = 0;
        while i < bytes.len() {
            let mut w = 0u32;
            for b in 0..4 {
                if i + b < bytes.len() {
                    w |= u32::from(bytes[i + b]) << (b * 8);
                }
            }
            words.push(w);
            i += 4;
        }
        // Null terminator word if length was an exact multiple of 4.
        if bytes.len() % 4 == 0 {
            words.push(0);
        }
        words
    }

    /// Finalizes the SPIR-V 1.6 module into a contiguous `Vec<u32>`.
    pub fn finish(self) -> Vec<u32> {
        let total = 5
            + self.caps.len()
            + self.mem_model.len()
            + self.entry_points.len()
            + self.exec_modes.len()
            + self.decorations.len()
            + self.types_globals.len()
            + self.functions.len();
        let mut out = Vec::with_capacity(total);
        out.push(SPIRV_MAGIC);
        out.push(SPIRV_VERSION_1_6);
        out.push(GENERATOR_MAGIC);
        out.push(self.next_id);
        out.push(0); // reserved schema
        out.extend_from_slice(&self.caps);
        out.extend_from_slice(&self.mem_model);
        out.extend_from_slice(&self.entry_points);
        out.extend_from_slice(&self.exec_modes);
        out.extend_from_slice(&self.decorations);
        out.extend_from_slice(&self.types_globals);
        out.extend_from_slice(&self.functions);
        out
    }
}

/// Emits a valid SPIR-V 1.6 compute shader (`local_size_x = 64`) that reads
/// `buf[gid.x]`, executes `alu_ops` dependent integer ALU instructions seeded
/// by `seed`, and writes the result back to `buf[gid.x]`.
///
/// Each distinct `(seed, alu_ops)` produces a genuinely distinct shader body
/// so the Vulkan driver cannot trivially deduplicate compilations.
pub fn emit_benchmark_compute(seed: u32, alu_ops: u32) -> Vec<u32> {
    let mut b = SpirvBuilder::new();

    SpirvBuilder::emit(&mut b.caps, OP_CAPABILITY, &[CAP_SHADER]);
    SpirvBuilder::emit(&mut b.mem_model, OP_MEMORY_MODEL, &[ADDR_LOGICAL, MEM_GLSL450]);

    // Types
    let ty_void = b.alloc_id();
    let ty_fn = b.alloc_id();
    let ty_u32 = b.alloc_id();
    let ty_uvec3 = b.alloc_id();
    let ty_ptr_in_uvec3 = b.alloc_id();
    let ty_rt_arr_u32 = b.alloc_id();
    let ty_ssbo_struct = b.alloc_id();
    let ty_ptr_ssbo_struct = b.alloc_id();
    let ty_ptr_ssbo_u32 = b.alloc_id();

    SpirvBuilder::emit(&mut b.types_globals, OP_TYPE_VOID, &[ty_void]);
    SpirvBuilder::emit(&mut b.types_globals, OP_TYPE_FUNCTION, &[ty_fn, ty_void]);
    SpirvBuilder::emit(&mut b.types_globals, OP_TYPE_INT, &[ty_u32, 32, 0]);
    SpirvBuilder::emit(&mut b.types_globals, OP_TYPE_VECTOR, &[ty_uvec3, ty_u32, 3]);
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_TYPE_POINTER,
        &[ty_ptr_in_uvec3, STORAGE_INPUT, ty_uvec3],
    );
    SpirvBuilder::emit(&mut b.types_globals, OP_TYPE_RUNTIME_ARRAY, &[ty_rt_arr_u32, ty_u32]);
    SpirvBuilder::emit(&mut b.types_globals, OP_TYPE_STRUCT, &[ty_ssbo_struct, ty_rt_arr_u32]);
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_TYPE_POINTER,
        &[ty_ptr_ssbo_struct, STORAGE_STORAGE_BUFFER, ty_ssbo_struct],
    );
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_TYPE_POINTER,
        &[ty_ptr_ssbo_u32, STORAGE_STORAGE_BUFFER, ty_u32],
    );

    // Constants
    let c_zero = b.alloc_id();
    let c_mul = b.alloc_id();
    let c_xor = b.alloc_id();
    let c_add = b.alloc_id();
    SpirvBuilder::emit(&mut b.types_globals, OP_CONSTANT, &[ty_u32, c_zero, 0]);
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_CONSTANT,
        &[ty_u32, c_mul, 0x9e37_79b1u32.wrapping_add(seed * 2)],
    );
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_CONSTANT,
        &[ty_u32, c_xor, 0x85eb_ca6bu32 ^ seed.wrapping_mul(0x27d4_eb2d)],
    );
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_CONSTANT,
        &[ty_u32, c_add, seed.wrapping_add(17)],
    );

    // Globals
    let var_gid = b.alloc_id();
    let var_ssbo = b.alloc_id();
    SpirvBuilder::emit(&mut b.types_globals, OP_VARIABLE, &[ty_ptr_in_uvec3, var_gid, STORAGE_INPUT]);
    SpirvBuilder::emit(
        &mut b.types_globals,
        OP_VARIABLE,
        &[ty_ptr_ssbo_struct, var_ssbo, STORAGE_STORAGE_BUFFER],
    );

    // Entry point & execution mode (SPIR-V 1.4+ lists all used globals in OpEntryPoint)
    let fn_main = b.alloc_id();
    let mut ep = vec![EXEC_MODEL_GLCOMPUTE, fn_main];
    ep.extend(SpirvBuilder::encode_string("main"));
    ep.push(var_gid);
    ep.push(var_ssbo);
    SpirvBuilder::emit(&mut b.entry_points, OP_ENTRY_POINT, &ep);
    SpirvBuilder::emit(
        &mut b.exec_modes,
        OP_EXECUTION_MODE,
        &[fn_main, EXEC_MODE_LOCAL_SIZE, 64, 1, 1],
    );

    // Decorations
    SpirvBuilder::emit(&mut b.decorations, OP_DECORATE, &[var_gid, DEC_BUILTIN, BUILTIN_GLOBAL_INVOCATION_ID]);
    SpirvBuilder::emit(&mut b.decorations, OP_DECORATE, &[ty_rt_arr_u32, DEC_ARRAY_STRIDE, 4]);
    SpirvBuilder::emit(&mut b.decorations, OP_DECORATE, &[ty_ssbo_struct, DEC_BLOCK]);
    SpirvBuilder::emit(&mut b.decorations, OP_MEMBER_DECORATE, &[ty_ssbo_struct, 0, DEC_OFFSET, 0]);
    SpirvBuilder::emit(&mut b.decorations, OP_DECORATE, &[var_ssbo, DEC_DESCRIPTOR_SET, 0]);
    SpirvBuilder::emit(&mut b.decorations, OP_DECORATE, &[var_ssbo, DEC_BINDING, 0]);

    // Function body
    let lbl_entry = b.alloc_id();
    SpirvBuilder::emit(&mut b.functions, OP_FUNCTION, &[ty_void, fn_main, 0, ty_fn]);
    SpirvBuilder::emit(&mut b.functions, OP_LABEL, &[lbl_entry]);

    let gid_vec = b.alloc_id();
    let gid_x = b.alloc_id();
    let elem_ptr = b.alloc_id();
    let mut acc = b.alloc_id();

    SpirvBuilder::emit(&mut b.functions, OP_LOAD, &[ty_uvec3, gid_vec, var_gid]);
    SpirvBuilder::emit(&mut b.functions, OP_COMPOSITE_EXTRACT, &[ty_u32, gid_x, gid_vec, 0]);
    SpirvBuilder::emit(
        &mut b.functions,
        OP_ACCESS_CHAIN,
        &[ty_ptr_ssbo_u32, elem_ptr, var_ssbo, c_zero, gid_x],
    );
    SpirvBuilder::emit(&mut b.functions, OP_LOAD, &[ty_u32, acc, elem_ptr]);

    for step in 0..alu_ops {
        let next = b.alloc_id();
        match step % 3 {
            0 => SpirvBuilder::emit(&mut b.functions, OP_IMUL, &[ty_u32, next, acc, c_mul]),
            1 => SpirvBuilder::emit(&mut b.functions, OP_BITWISE_XOR, &[ty_u32, next, acc, c_xor]),
            _ => SpirvBuilder::emit(&mut b.functions, OP_IADD, &[ty_u32, next, acc, c_add]),
        }
        acc = next;
    }

    SpirvBuilder::emit(&mut b.functions, OP_STORE, &[elem_ptr, acc]);
    SpirvBuilder::emit(&mut b.functions, OP_RETURN, &[]);
    SpirvBuilder::emit(&mut b.functions, OP_FUNCTION_END, &[]);

    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_valid_spirv_1_6_header_and_instructions() {
        let words = emit_benchmark_compute(42, 16);
        assert!(words.len() > 30);
        assert_eq!(words[0], SPIRV_MAGIC);
        assert_eq!(words[1], SPIRV_VERSION_1_6);
        assert!(words[3] > 10, "ID bound must cover allocated IDs");
        // Walk every instruction header to ensure exact stream framing.
        let mut idx = 5;
        while idx < words.len() {
            let wc = (words[idx] >> 16) as usize;
            assert!(wc >= 1, "zero-length SPIR-V instruction at word {idx}");
            assert!(idx + wc <= words.len(), "truncated SPIR-V instruction at word {idx}");
            idx += wc;
        }
        assert_eq!(idx, words.len());
    }
}
