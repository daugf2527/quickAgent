// Coordinates are logical pixels relative to the top of the composer card.
struct Snow {
    rect: vec4f, // width, strip height, card rim, elapsed seconds
    flags: vec4f, // dark theme, sRGB target, moonlight
    drift: array<vec4f, 32>,
}
@group(0) @binding(0) var<uniform> snow: Snow;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex fn vertex(@builtin(vertex_index) id: u32) -> Vertex {
    let uv = vec2f(f32((id << 1u) & 2u), f32(id & 2u));
    return Vertex(vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1), uv);
}

fn hash(p: vec2f) -> f32 {
    let a = fract(p.xyx * vec3f(0.1031, 0.1030, 0.0973));
    let b = a + dot(a, a.yzx + 33.33);
    return fract((b.x + b.y) * b.z);
}

fn noise(x: f32) -> f32 {
    let i = floor(x);
    let t = smoothstep(0.0, 1.0, fract(x));
    return mix(hash(vec2f(i, 17)), hash(vec2f(i + 1.0, 17)), t);
}

fn bucket(i: u32) -> f32 {
    return snow.drift[i / 4u][i % 4u];
}

fn accumulation(u: f32) -> f32 {
    let s = clamp(u, 0.0, 1.0) * 127.0;
    let i = u32(s);
    return mix(bucket(i), bucket(min(127u, i + 1u)), smoothstep(0.0, 1.0, fract(s)));
}

// Randomly offset rounded clumps with a compact support: zero slope at the
// cell boundaries so neighboring clumps can be layered without seams.
fn clump(x: f32) -> f32 {
    let cell = floor(x);
    let center = 0.32 + 0.36 * hash(vec2f(cell, 41));
    let radius = 0.14 + 0.17 * hash(vec2f(cell, 83));
    let k = max(0.0, 1.0 - pow(abs(fract(x) - center) / radius, 2.0));
    return k * k * (0.25 + 0.75 * hash(vec2f(cell, 55)));
}

// Rounded intersection of two half-planes, negative inside.
fn rounded_max(a: f32, b: f32, radius: f32) -> f32 {
    let h = max(radius - abs(a - b), 0.0);
    return max(a, b) + h * h * 0.25 / radius;
}

fn profile(x: f32) -> vec2f {
    let edge = min(x, snow.rect.x - x);
    let mass = accumulation(x / snow.rect.x);
    // Wide drifts, independent short ridges, then fine wind-broken powder.
    let hills = 6.7 * noise(x / 92.0 + 3.4) + 3.6 * noise(x / 33.0 + 28.0);
    let tufts = 4.6 * clump(x / 64.0 + 4.3) + 1.7 * clump(x / 21.0 + 6.2);
    let depth = 4.2 + hills + tufts + mass * 0.48;
    let height = depth - max(0.0, depth - 17.0) * 0.72;
    // Follow the card's 16px corner. The downward lip stays in its padding.
    let arc = 16.0 - sqrt(max(0.0, 256.0 - pow(max(16.0 - edge, 0.0), 2.0)));
    let top = arc - height * (0.40 + 0.60 * smoothstep(0.0, 32.0, edge))
        + 0.72 * (noise(x / 3.2) - 0.5);
    let lip = 1.15 + 1.6 * noise(x / 24.0 + 81.0) + 4.7 * clump(x / 83.0 + 0.6)
        + 1.5 * clump(x / 26.0 + 14.7) + 0.06 * mass;
    let bottom = min(8.4, arc + lip);
    return vec2f(top, bottom);
}

@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    let p = in.uv * snow.rect.xy - vec2f(0, snow.rect.z);
    let x = p.x;
    let dark = snow.flags.x;
    let edge = min(x, snow.rect.x - x);
    let section = profile(x);
    let top = section.x;
    let bottom = section.y;
    let body = rounded_max(top - p.y, p.y - bottom, 1.6);
    let sd = rounded_max(body, 3.0 - edge, 4.2);
    let aa = max(0.24, 0.63 * fwidth(sd));
    let coverage = 1.0 - smoothstep(-aa, aa, sd);

    // Average across the fine powder, not over a single GPU pixel pair.
    // The wider normal footprint keeps highlights soft at fractional DPI.
    let t = clamp((p.y - top) / max(1.0, bottom - top), 0.0, 1.0);
    let gradient = (profile(x + 1.65) - profile(x - 1.65)) / 3.3;
    let slope = mix(gradient.x, -gradient.y, t);
    let normal = normalize(vec3f(slope, t * 2.0 - 1.0, 0.58));
    let light = dot(normal, normalize(vec3f(-0.48, -0.82, 0.45)));
    let side = smoothstep(0.38, 1.0, t + (noise(x / 16.0) - 0.5) * 0.17);
    var rgb: vec3f;
    if dark > 0.5 {
        let shade = vec3f(0.32, 0.55, 0.78);
        let powder = vec3f(0.82, 0.92, 1.0);
        rgb = mix(powder, shade, side * 0.90) + vec3f(0.105, 0.070, 0.045) * light;
        let rim = 1.0 - smoothstep(0.0, 1.7, abs(sd));
        rgb = mix(rgb, vec3f(0.95, 0.99, 1.0), rim * (0.68 - 0.38 * t));
    } else {
        // Daylight: let the sunlit crest blend into the paper. The blue is
        // scattered through the thicker folds, not drawn around the silhouette.
        let sun = smoothstep(0.48, 0.98, light);
        let powder = mix(vec3f(0.905, 0.948, 0.977), vec3f(0.995, 0.993, 0.985), sun);
        let fold = smoothstep(0.0, 0.7, -light);
        let ice = mix(vec3f(0.844, 0.915, 0.966), vec3f(0.748, 0.834, 0.914), fold);
        rgb = mix(powder, ice, side);
        // A broad, broken band of reflected sky on the shaded slopes only.
        let sky = (1.0 - smoothstep(0.0, 3.5, p.y - top)) * (1.0 - sun);
        rgb = mix(rgb, vec3f(0.825, 0.899, 0.951), sky * 0.52);
    }
    // A silver rim above cooler folds, without lifting the shadow under the card.
    rgb += snow.flags.z * (vec3f(0.04, 0.07, 0.10) * max(light, 0.0)
        - vec3f(0.16, 0.11, 0.035) * (0.32 + side));
    let grain = hash(floor(p * 1.5));
    let crystal = smoothstep(0.968, 0.998, hash(floor(p))) *
        (0.6 + 0.4 * sin(snow.rect.w * 2.4 + 38.0 * grain));
    rgb += vec3f((grain - 0.5) * mix(0.042, 0.063, dark) + crystal * 0.38);

    // Composite the diffuse contact shadow behind the antialiased snow.
    let shadow = (1.0 - smoothstep(0.0, mix(4.5, 3.45, dark), sd)) * smoothstep(-1.5, 1.0, p.y)
        * smoothstep(1.0, 8.0, edge) * mix(0.22, 0.56, dark);
    let alpha = coverage + (1.0 - coverage) * shadow;
    let shadow_color = mix(vec3f(0.647, 0.769, 0.855), vec3f(0.03, 0.09, 0.19), dark);
    rgb = mix(shadow_color, rgb, coverage / max(alpha, 0.001));
    rgb = clamp(rgb, vec3f(0.0), vec3f(1.0));
    if snow.flags.y > 0.5 {
        rgb = select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045));
    }
    return vec4f(rgb, alpha);
}
