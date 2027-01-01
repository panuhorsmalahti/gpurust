// Prefix sums, for every program that runs on the GPU.
#define BLK 256u

// Exclusive scan in three steps: per-block totals, scan of totals, per-block scan.
extern "C" __global__ void k_scan_reduce(const u32* v, u32 n, u32* totals) {
    __shared__ u32 s[BLK];
    u32 t = threadIdx.x, i = blockIdx.x * BLK + t;
    s[t] = i < n ? v[i] : 0;
    __syncthreads();
    for (u32 h = BLK / 2; h; h >>= 1) {
        if (t < h) s[t] += s[t + h];
        __syncthreads();
    }
    if (t == 0) totals[blockIdx.x] = s[0];
}

extern "C" __global__ void k_scan_totals(u32* totals, u32 nblocks, u32* sum) {
    u32 acc = 0;
    for (u32 i = 0; i < nblocks; i++) { u32 v = totals[i]; totals[i] = acc; acc += v; }
    *sum = acc;
}

extern "C" __global__ void k_scan_apply(u32* v, u32 n, const u32* totals) {
    __shared__ u32 s[2][BLK];
    u32 t = threadIdx.x, i = blockIdx.x * BLK + t;
    s[0][t] = (t && i - 1 < n) ? v[i - 1] : 0;
    __syncthreads();
    u32 cur = 0;
    for (u32 h = 1; h < BLK; h <<= 1) {
        s[cur ^ 1][t] = s[cur][t] + (t >= h ? s[cur][t - h] : 0);
        cur ^= 1;
        __syncthreads();
    }
    if (i < n) v[i] = s[cur][t] + totals[blockIdx.x];
}
