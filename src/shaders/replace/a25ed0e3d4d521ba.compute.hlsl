// a25ed0e3d4d521ba, compute: WindNew:CS_ProjectionIteration.
// 3D Jacobi pressure-Poisson iteration on a 4x4x4 voxel tile with 1-voxel halo
// in groupshared memory (6x6x6). Dispatched 10x per frame (~30,593 groups/frame).
//
// Optimizations vs translated DXIL:
// - Replaces 4 full all-memory barriers (barrier(9)) with 1 GroupMemoryBarrierWithGroupSync().
// - Replaces 7x 22-instruction software IEEE-754 class expansions (154 ops) with native isnan().

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };

ByteAddressBuffer table_lists : register(t252, space1);
ByteAddressBuffer view_shifts : register(t253, space1);

static const uint NULL_SLOT = 999999u;
static const uint HEAP_VIEW_SLOT = 606783u;
static const uint MAX_BYTE = 2147483584u;

groupshared float lds[216];

uint table_entry(uint b) { return table_lists.Load(((ud[1].y + b) >> 5u) << 2u); }

uint lds_idx(int x, int y, int z)
{
    return uint((x + 1) * 36 + (y + 1) * 6 + (z + 1));
}

float read_cbv_f32(uint e, uint byte_off)
{
    bool in_heap = (e >> 31u) != 0u;
    uint slot = min(in_heap ? HEAP_VIEW_SLOT : e, NULL_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    uint shift = in_heap ? (e << 4u) : view_shifts.Load(min(e, 2097151u) << 2u);
    uint at = byte_off + shift;
    return asfloat(buf.Load(min(at < shift ? byte_off : at, MAX_BYTE)));
}

[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint flat : SV_GroupIndex)
{
    uint tx = flat & 3u;
    uint ty = (flat >> 2u) & 3u;
    uint tz = flat >> 4u;

    int3 base = int3(group << 2u) + 1;
    int3 p = base + int3(tx, ty, tz);

    RWTexture3D<float4> src_tex = ResourceDescriptorHeap[min(table_entry(64u), NULL_SLOT)];
    float4 center = src_tex.Load(p);
    lds[lds_idx(int(tx), int(ty), int(tz))] = center.x;

    // Load X/Y halo faces (all 64 threads load 1 halo texel each).
    int hx = (ty < 2u) ? int(tx) : ((ty < 3u) ? -1 : 4);
    int hy = (ty < 2u) ? ((ty == 0u) ? -1 : 4) : int(tx);
    lds[lds_idx(hx, hy, int(tz))] = src_tex.Load(base + int3(hx, hy, int(tz))).x;

    // Load Z halo faces (32 threads with tz < 2).
    if (tz < 2u)
    {
        int hz = (tz == 0u) ? -1 : 4;
        lds[lds_idx(int(tx), int(ty), hz)] = src_tex.Load(base + int3(int(tx), int(ty), hz)).x;
    }

    GroupMemoryBarrierWithGroupSync();

    if (isnan(center.x))
        return;

    float n_xm = lds[lds_idx(int(tx) - 1, int(ty), int(tz))];
    float n_xp = lds[lds_idx(int(tx) + 1, int(ty), int(tz))];
    float n_ym = lds[lds_idx(int(tx), int(ty) - 1, int(tz))];
    float n_yp = lds[lds_idx(int(tx), int(ty) + 1, int(tz))];
    float n_zm = lds[lds_idx(int(tx), int(ty), int(tz) - 1)];
    float n_zp = lds[lds_idx(int(tx), int(ty), int(tz) + 1)];

    float sum = (isnan(n_xm) ? center.x : n_xm)
              + (isnan(n_xp) ? center.x : n_xp)
              + (isnan(n_ym) ? center.x : n_ym)
              + (isnan(n_yp) ? center.x : n_yp)
              + (isnan(n_zm) ? center.x : n_zm)
              + (isnan(n_zp) ? center.x : n_zp);

    float h = read_cbv_f32(table_entry(0u), 168u);
    float p_new = mad(-(h * h), center.y, sum) * (1.0f / 6.0f);

    RWTexture3D<float4> dst_tex = ResourceDescriptorHeap[min(table_entry(32u), NULL_SLOT)];
    float prev_y = dst_tex.Load(p).y;
    dst_tex[p] = float4(p_new, prev_y, p_new, p_new);
}
