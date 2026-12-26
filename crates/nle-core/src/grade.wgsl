// PrismLab WGSL compute shader for lift / gamma / gain / offset / contrast / saturation.
// Mirrors `grade_working_rgb` in color.rs: sRGB -> linear light -> grade -> sRGB.

struct GradeParams {
    lift: f32,
    gamma: f32,
    gain: f32,
    offset: f32,
    contrast: f32,
    saturation: f32,
    _pad0: f32,
    _pad1: f32,
};

@group(0) @binding(0) var<uniform> params: GradeParams;
@group(0) @binding(1) var<storage, read> src: array<u32>;
@group(0) @binding(2) var<storage, read_write> dst: array<u32>;

fn srgb_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb(c_in: f32) -> f32 {
    let c = clamp(c_in, 0.0, 1.0);
    if (c <= 0.0031308) {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= arrayLength(&src)) {
        return;
    }
    let px = src[i];
    let a = f32((px >> 24u) & 255u);
    var c = vec3<f32>(
        srgb_to_linear(f32(px & 255u) / 255.0),
        srgb_to_linear(f32((px >> 8u) & 255u) / 255.0),
        srgb_to_linear(f32((px >> 16u) & 255u) / 255.0)
    );

    // Gain (linear light).
    let gain = max(params.gain, 0.0);
    c = c * gain;

    // Lift.
    let lift = clamp(params.lift, -1.0, 1.0);
    c = c + vec3<f32>(lift, lift, lift) * max(vec3<f32>(1.0, 1.0, 1.0) - c, vec3<f32>(0.0, 0.0, 0.0));

    // Offset.
    let offset = clamp(params.offset, -1.0, 1.0);
    c = c + vec3<f32>(offset, offset, offset);

    // Contrast around 18% linear grey.
    let contrast = max(params.contrast, 0.0);
    c = (c - vec3<f32>(0.18, 0.18, 0.18)) * contrast + vec3<f32>(0.18, 0.18, 0.18);

    // Gamma: +1 brightens, -1 darkens.
    let gamma = clamp(params.gamma, -1.0, 1.0);
    let exponent = pow(2.0, -gamma);
    c = pow(clamp(c, vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0)), vec3<f32>(exponent, exponent, exponent));

    // Saturation around Rec.709 luma.
    let luma = c.x * 0.2126 + c.y * 0.7152 + c.z * 0.0722;
    let saturation = max(params.saturation, 0.0);
    c = clamp(vec3<f32>(luma, luma, luma) + (c - vec3<f32>(luma, luma, luma)) * saturation, vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0));

    let r = u32(round(linear_to_srgb(c.x) * 255.0));
    let g = u32(round(linear_to_srgb(c.y) * 255.0));
    let b = u32(round(linear_to_srgb(c.z) * 255.0));
    dst[i] = r | (g << 8u) | (b << 16u) | (u32(a) << 24u);
}
