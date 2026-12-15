// Logical card coordinates; a single draw instantiates only the wet patches.
struct Bead {
    shape: vec4f,
    companion: vec4f,
}
struct Glass {
    rect: vec4f, // size, remaining water, active rain time
    flags: vec4f, // dark, sRGB framebuffer, moonlight
    beads: array<Bead, 40>,
}
@group(0) @binding(0) var<uniform> glass: Glass;
struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) @interpolate(flat) index: u32,
}

@vertex fn vertex(@builtin(vertex_index) id: u32, @builtin(instance_index) index: u32) -> Vertex {
    let b = glass.beads[index];
    let uv = array<vec2f, 6>(vec2f(0,0), vec2f(1,0), vec2f(0,1), vec2f(1,0), vec2f(1,1), vec2f(0,1));
    let main = vec2f(1, b.shape.w) * b.shape.z;
    let lo = min(min(-main, b.companion.xy - b.companion.z), vec2f(0, -b.companion.w)) - 2.0;
    let hi = max(main, b.companion.xy + b.companion.z) + 2.5;
    let p = mix(lo, hi, uv[id]);
    let clip = ((b.shape.xy + p) / glass.rect.xy) * vec2f(2, -2) + vec2f(-1, 1);
    return Vertex(vec4f(clip, 0, 1), p, index);
}

// Return signed distance, local surface normal in XY and optical radius.
fn lens(p: vec2f, b: Bead) -> vec4f {
    let a = p / vec2f(1, b.shape.w);
    let d = length(a) - b.shape.z;
    let c = p - b.companion.xy;
    let e = length(c) - b.companion.z;
    let k = max(0.001, b.companion.z * 0.74);
    let blend = clamp(0.5 + 0.5 * (d - e) / k, 0.0, 1.0) * smoothstep(0.0, 0.3, b.companion.z);
    let xy = mix(a / max(0.1, b.shape.z), c / max(0.1, b.companion.z), blend);
    return vec4f(mix(d, e, blend) - k * blend * (1.0 - blend), xy, mix(b.shape.z, b.companion.z, blend));
}

@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    let b = glass.beads[in.index];
    let p = in.local;
    let pos = p + b.shape.xy;
    let side = min(pos.x, glass.rect.x - pos.x);
    let dark = glass.flags.x;
    // Never paint into the text padding, even for a stretched falling droplet.
    let margin = 1.0 - smoothstep(10.5, 12.0, min(side, pos.y));
    let corner = max(vec2f(16.0) - vec2f(side, pos.y), vec2f(0));
    let clip = margin * (1.0 - smoothstep(15.0, 16.0, length(corner)));
    let field = lens(p, b);
    let aa = clamp(fwidth(field.x) * 0.61, 0.26, 0.8);
    let coverage = (1.0 - smoothstep(-aa, aa, field.x)) * smoothstep(0.0, 0.65, field.w);
    let q = field.yz;
    let z = sqrt(max(0.001, 1.0 - dot(q, q)));
    let n = normalize(vec3f(q, z));
    let fresnel = pow(1.0 - z, 2.0);
    // Approximate refraction against a virtual window, not the actual editor texture.
    let ray = refract(vec3f(0, 0, -1), n, 0.752);
    let horizon = smoothstep(-0.12, 0.22, ray.y + ray.x * 0.22);
    let glint = 0.03 * sin(glass.rect.w * 1.2 + b.shape.x);
    let highlight = normalize(vec3f(-0.41 + glint, -0.60, 0.72));
    let spec = pow(max(0.0, dot(n, highlight)), 21.0);
    let arc = smoothstep(0.52, 0.92, -n.y - 0.36 * n.x) * smoothstep(0.4, 0.76, length(q));
    let focus = exp(-20.0 * dot(q - vec2f(0.21, 0.52), q - vec2f(0.21, 0.52)));
    let light = clamp(spec + arc * 0.64 + focus * 0.83 + 0.17 * fresnel, 0.0, 1.0);
    let cool = mix(vec3f(0.40, 0.60, 0.70), vec3f(0.20, 0.39, 0.53), dark);
    let silver = mix(mix(vec3f(1.0), vec3f(0.77, 0.92, 1.0), dark),
        vec3f(0.65, 0.83, 1.0), glass.flags.z * (1.0 - spec));
    let reflection = min(1.0, light * mix(1.5, 1.0, dark) + 0.22 * arc * glass.flags.z);
    let tint = mix(cool * (0.70 + horizon * 0.44), silver, reflection);
    let body = coverage * clamp(0.24 + 0.24 * horizon + 0.22 * fresnel + light * 0.56, 0.0, 0.97);
    let shadow = (1.0 - smoothstep(0.0, 1.7, field.x)) * smoothstep(-0.2, 0.8, q.y)
        * smoothstep(0.0, 1.7, field.w) * 0.21;
    let trail = (1.0 - smoothstep(0.15, 1.5, abs(p.x))) * smoothstep(-b.companion.w, 0.01, p.y)
        * (1.0 - smoothstep(-1.0, 0.0, p.y)) * smoothstep(0.0, 3.0, b.companion.w) * 0.23;
    let under = shadow + trail;
    let alpha = body + (1.0 - body) * under;
    let base = mix(vec3f(0.04, 0.11, 0.16), mix(cool, silver * 0.76, dark), trail / max(0.001, under));
    var rgb = mix(base, tint, body / max(0.001, alpha));
    if glass.flags.y > 0.5 {
        rgb = select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045));
    }
    return vec4f(rgb, alpha * clip * smoothstep(0.0, 0.68, glass.rect.z));
}
