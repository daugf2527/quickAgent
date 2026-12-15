// Colours authored in display space. The palette includes the warm paper theme.
struct Sky {
    rect: vec4f, // width, height, weather kind, seconds
    paper: vec4f, // RGB, dark
    flags: vec4f, // sRGB attachment, left fade, top/right fade, bottom fade
    light: vec4f, // direct sun, moonlight, dawn, dusk
}
@group(0) @binding(0) var<uniform> sky: Sky;
struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1), uv);
}
fn hash(p: vec2f) -> f32 {
    var q = fract(p.xyx * vec3f(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}
fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f*f*(3.0-2.0*f);
    return mix(mix(hash(i), hash(i + vec2f(1,0)), u.x),
               mix(hash(i + vec2f(0,1)), hash(i+1.0), u.x), u.y);
}
fn vapour(p: vec2f) -> f32 {
    let rot = mat2x2f(1.76, 1.23, -1.23, 1.76);
    let q = rot*p + 12.5;
    let r = rot*q + 31.7;
    return 0.51*noise(p) + 0.27*noise(q) + 0.15*noise(r) + 0.07*noise(rot*r);
}
fn shaft(x: f32, centre: f32, width: f32) -> f32 {
    let k = (x-centre)/width;
    return exp2(-k*k);
}
fn daylight(uv: vec2f, time: f32, dark: f32) -> vec3f {
    // Radiate from a point outside the top right of the pane. Light fans out
    // with distance. Irregular gaps and penumbrae keep this from reading as stripes.
    let d = vec2f(1.14-uv.x, uv.y+0.20);
    let dist = length(d);
    let a = d.x / (d.x+d.y);
    let drift = 0.005*sin(time*0.24);
    let fan = shaft(a,0.482+drift,0.042) + 0.87*shaft(a,0.574,0.020)
        + 0.54*shaft(a,0.426,0.011) + 0.44*shaft(a,0.678-drift,0.051)
        + 0.58*shaft(a,0.318,0.047) + 0.32*shaft(a,0.541,0.009);
    let gaps = noise(vec2f(a*88.0, 7.4+time*0.065));
    let haze = noise(uv*vec2f(4,6)+vec2f(time*0.016,4));
    let falloff = 1.0-smoothstep(0.44,1.68,dist);
    let beams = fan * (0.64+0.42*gaps) * (0.77+0.29*haze) * falloff;
    let bloom = exp2(-5.2*dist*dist);
    let light = clamp(beams + bloom*0.86, 0.0, 1.0);
    // Sparse floating dust caught only in the sunlit volume.
    let cell = (uv*sky.rect.xy + vec2f(-2.4, 3.6)*time)/62.0;
    let seed = hash(floor(cell));
    let offset = vec2f(seed, hash(floor(cell)+6.0))*0.72+0.14;
    let mote = length(fract(cell)-offset)*62.0;
    let dust = (1.0-smoothstep(0.1,1.9,mote))*light*seed;
    let shade = mix(sky.paper.rgb, vec3f(0.73,0.80,0.92), 0.46*falloff + 0.08);
    // White paper cannot get brighter. Put amber in the penumbra and a thin
    // near-white core in the strongest shaft, against cool skylight.
    let core = shaft(a,0.488+drift,0.015)*falloff;
    let warm = mix(vec3f(1,0.76,0.31), vec3f(1,0.96,0.79), min(1.0,bloom+core*0.77));
    let day = mix(shade, warm, min(1.0,beams*1.02+bloom*0.55)) - dust*vec3f(0.02,0.19,0.36);
    let night = sky.paper.rgb + vec3f(0.025,0.039,0.065)*falloff
        + vec3f(0.25,0.165,0.062)*beams + vec3f(0.31,0.205,0.086)*bloom
        + vec3f(0.49,0.41,0.27)*dust;
    return mix(day, night, dark);
}
fn overcast(uv: vec2f, time: f32, dark: f32) -> vec3f {
    let p = uv*vec2f(3.6,5.6) + vec2f(3.9-time*0.035, 8.5);
    let cloud = vapour(p);
    let far = noise(p*0.62+vec2f(time*0.012, 7.5));
    let billow = smoothstep(0.29,0.69,cloud+0.13*(far-0.5));
    let lining = smoothstep(0.42,0.59,cloud)*(1.0-smoothstep(0.59,0.77,cloud));
    let blue = mix(vec3f(0.61,0.79,0.96), vec3f(0.07,0.16,0.26),dark);
    let white = mix(vec3f(0.97,0.98,1), vec3f(0.23,0.31,0.39),dark);
    let sky_color = mix(blue, white, billow) + 0.066*lining - 0.06*far;
    let weight = (0.68-0.28*uv.y) * (0.72+0.28*far);
    return mix(sky.paper.rgb, sky_color, weight);
}
fn mist(uv: vec2f, time: f32, dark: f32) -> vec3f {
    let wind = time*0.027;
    let warp = noise(uv*vec2f(3.2,4.4)+wind);
    let p = vec2f(uv.x*3.1-wind,uv.y*8.4 + 1.35*warp);
    let ribbon = vapour(p);
    let bank = noise(uv*vec2f(2.6,4.9)+vec2f(wind*0.7,5));
    let density = smoothstep(0.18,0.82,0.51*ribbon + 0.49*bank);
    let tint = mix(vec3f(0.49,0.66,0.70), vec3f(0.34,0.48,0.50),dark);
    return mix(sky.paper.rgb, tint, (0.14+0.50*density)*(0.54+0.46*uv.y));
}
// Logical pixel coordinates keep the moon circular and the stars pin-sized on resize.
fn moonlight(uv: vec2f, time: f32, dark: f32, stars: bool) -> vec3f {
    let size = sky.rect.xy;
    let radius = clamp(min(size.x, size.y)*0.033, 10.0, 29.0);
    let p = (uv - vec2f(0.715,0.246)) * size / radius;
    let r = length(p);
    let halo = exp2(-0.057*r*r) + 0.42*exp2(-0.86*r*r);
    let moon = (1.0-smoothstep(0.97,1.03,r)) * smoothstep(0.88,0.95,length(p-vec2f(0.38,-0.22)));
    let beam = shaft(uv.x+0.55*uv.y,0.85,0.19)*(1.0-uv.y);
    let wash = mix(vec3f(0.66,0.73,0.88),vec3f(0.07,0.13,0.26),dark);
    var color = mix(sky.paper.rgb,wash,0.82-0.38*uv.y);
    let scatter = mix(vec3f(0.07,0.08,0.10),vec3f(0.10,0.17,0.25),dark);
    color += (0.32*beam+halo)*scatter;
    // Keep the silver crescent legible against white paper, even inside the halo.
    color -= (1.0-dark)*vec3f(0.19,0.15,0.08)*exp2(-0.24*r*r);
    if stars {
        let dust = (uv*size+time*vec2f(-1.6,2.3))/82.0;
        let mote = length(fract(dust)-0.15-0.70*vec2f(hash(floor(dust)),hash(floor(dust)+3.2)));
        color += vec3f(0.22,0.28,0.35)*beam*(1.0-smoothstep(0.002,0.024,mote));
        let cells = uv*size/49.0;
        let id = floor(cells);
        let seed = hash(id);
        let point = (fract(cells)-0.13-0.74*vec2f(hash(id+4.2),hash(id+9.1)))*49.0;
        let pulse = 0.78+0.22*sin(6.28*seed+time*(0.42+seed));
        let pin = 1.0-smoothstep(0.18,0.9+seed*0.95,length(point));
        let shine = pin + 0.16*exp2(-0.13*dot(point,point));
        let speck = shine*smoothstep(0.26,0.90,seed)*smoothstep(1.6,2.6,r)*pulse;
        color += vec3f(0.57,0.70,0.86)*speck*(1.0-0.65*uv.y);
    }
    return mix(color, vec3f(0.97,0.99,1.0),moon*0.93);
}

// A low band of apricot at dawn, rose against violet at sunset. No noon rays.
fn twilight(uv: vec2f, time: f32, dark: f32) -> vec3f {
    let evening = select(0.0,1.0,sky.light.w > 0.0);
    let x = mix(0.31,0.72,evening);
    let veil = noise(uv*vec2f(3.5,11.0)+time*0.012);
    let horizon = uv.y-0.56+(veil-0.5)*0.10;
    let cloud = exp2(-14.0*horizon*horizon-3.4*(uv.x-x)*(uv.x-x));
    let afterglow = exp2(-54.0*horizon*horizon-11.0*(uv.x-x)*(uv.x-x));
    let high = mix(vec3f(0.74,0.82,0.96),vec3f(0.72,0.66,0.88),evening);
    let low = mix(vec3f(1.0,0.75,0.52),vec3f(1.0,0.54,0.52),evening);
    let day_paper = mix(high,low,0.78*cloud) + vec3f(0.10,0.14,0.04)*afterglow;
    let ink = mix(vec3f(0.10,0.19,0.29),vec3f(0.19,0.13,0.30),evening)
        + low*(0.25*cloud+0.17*afterglow);
    return mix(sky.paper.rgb,mix(day_paper,ink,dark),0.88);
}

fn atmosphere(uv: vec2f, t: f32, dark: f32) -> vec3f {
    let kind = sky.rect.z;
    let day = sky.light.x;
    let night = sky.light.y;
    let twilight_weight = sky.light.z + sky.light.w;
    var rgb = vec3f(0);
    if day > 0.0 {
        if kind < 0.5 {
            rgb = daylight(uv,t,dark);
        } else if kind < 1.5 {
            rgb = overcast(uv,t,dark);
        } else if kind < 2.5 {
            rgb = mist(uv,t,dark);
        } else {
            let rain = mix(vec3f(0.52,0.69,0.86), vec3f(0.10,0.21,0.33),dark);
            let ice = mix(vec3f(0.66,0.83,0.98),vec3f(0.29,0.43,0.58),dark);
            rgb = mix(sky.paper.rgb,select(rain,ice,kind>3.5),0.11+0.32*(1.0-uv.y)*uv.x);
        }
        rgb *= day;
    }
    if night > 0.0 {
        var blue: vec3f;
        if kind < 1.5 || kind > 3.5 {
            blue = moonlight(uv,t,dark,kind<1.5);
            if kind > 0.5 && kind < 1.5 {
                let clouds = overcast(uv,t,dark);
                let cover = smoothstep(0.24,0.74,noise(uv*vec2f(4,6)-t*0.022));
                blue = mix(blue,clouds*vec3f(0.90,0.92,1.0),0.18+0.66*cover);
            }
        } else if kind < 2.5 {
            let fog = mist(uv,t,dark);
            blue = fog*mix(vec3f(0.91,0.93,1.0),vec3f(0.75,0.84,1.15),dark);
        } else {
            let storm = mix(vec3f(0.55,0.65,0.84),vec3f(0.07,0.15,0.32),dark);
            blue = mix(sky.paper.rgb,storm,0.35+0.47*(1.0-uv.y)*uv.x);
        }
        rgb += blue*night;
    }
    if twilight_weight > 0.0 {
        var glow = twilight(uv,t,dark);
        if kind > 0.5 && kind < 1.5 {
            glow = mix(glow,overcast(uv,t,dark),0.54);
        } else if kind > 1.5 && kind < 2.5 {
            glow = mix(glow,mist(uv,t,dark),0.68);
        } else if kind > 2.5 {
            glow = mix(glow,sky.paper.rgb,0.30);
        }
        rgb += glow*twilight_weight;
    }
    return rgb;
}

@fragment fn fragment(v: Vertex) -> @location(0) vec4f {
    let t = sky.rect.w;
    let dark = sky.paper.w;
    let uv = v.uv;
    var rgb = atmosphere(uv,t,dark);
    rgb = clamp(rgb + (hash(floor(v.position.xy))-0.5)/255.0, vec3f(0), vec3f(1));
    if sky.flags.x > 0.5 {
        rgb = select(pow((rgb+0.055)/1.055, vec3f(2.4)), rgb/12.92, rgb <= vec3f(0.04045));
    }
    // Fade alpha, not RGB: the original paper and foliage show through on all
    // themes. Independent ramps round the corners without a diagonal seam.
    let near = smoothstep(vec2f(0), sky.flags.yz, uv);
    let far = smoothstep(vec2f(0), sky.flags.zw, vec2f(1) - uv);
    let coverage = near.x * near.y * far.x * far.y;
    return vec4f(rgb, 0.72 * coverage);
}
