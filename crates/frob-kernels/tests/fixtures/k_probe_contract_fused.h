// synthetic: N21c-30 spark.fused-form (KA-526), test-only kernel.
#ifdef __METAL_VERSION__
#define FROB_MUTANT_FMA_F32(a, b, c) fma((a), (b), (c))
#else
#define FROB_MUTANT_FMA_F32(a, b, c) fmaf((a), (b), (c))
#endif

FROB_KERNEL(k_probe_contract_fused, FROB_BUF(f32, out_fixed, 0))
    if (frob_gid == 0u) {
        const f32 a = FROB_F32_BITS(0x3f800800u);
        const f32 c = FROB_F32_BITS(0x3f801000u);
        out_fixed[0] = FROB_MUTANT_FMA_F32(a, a, -c);
    }
FROB_KERNEL_END
