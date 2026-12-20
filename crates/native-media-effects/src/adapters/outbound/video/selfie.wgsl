// Fixed batch of one, planar NCHW, square feature maps. Weights are OIHW.
struct Layer {
    op: u32, side: u32, out_side: u32, count: u32,
    channels_per_group: u32, kernel: u32, stride: u32, pad: u32,
}
@group(0) @binding(0) var<uniform> p: Layer;
@group(0) @binding(1) var<storage,read> a: array<f32>;
@group(0) @binding(2) var<storage,read> b: array<f32>;
@group(0) @binding(3) var<storage,read> bias: array<f32>;
@group(0) @binding(4) var<storage,read_write> output: array<f32>;

fn read_pixel(c:u32, x:u32, y:u32) -> f32 {
    return a[(c*p.side + min(y,p.side-1u))*p.side + min(x,p.side-1u)];
}

@compute @workgroup_size(128)
fn infer(@builtin(global_invocation_id) id:vec3<u32>) {
    let i = id.x;
    if (i >= p.count) { return; }
    let plane = p.side*p.side;
    let c = i/(p.out_side*p.out_side);
    let x = i%p.out_side;
    let y = (i/p.out_side)%p.out_side;
    var v = 0.0;
    switch p.op {
        case 0u, 1u, 2u: {
            v = bias[c];
            let n = p.channels_per_group;
            if (p.kernel == 1u) {
                for (var k=0u; k<n; k++) {
                    v += a[k*plane + i%plane]*b[c*n+k];
                }
            } else {
                // Either a dense RGB stem or one independent kernel per channel.
                let start = select(0u,c,n==1u);
                for (var k=0u; k<n; k++) {
                    for (var dy=0u; dy<p.kernel; dy++) {
                        let sy = y*p.stride+dy-p.pad;
                        for (var dx=0u; dx<p.kernel; dx++) {
                            let sx = x*p.stride+dx-p.pad;
                            if (sx<p.side && sy<p.side) {
                                v += read_pixel(start+k,sx,sy)*b[((c*n+k)*p.kernel+dy)*p.kernel+dx];
                            }
                        }
                    }
                }
            }
            if (p.op==1u) { v=max(v,0.0); }
            if (p.op==2u) { v*=clamp(v/6.0+0.5,0.0,1.0); }
        }
        case 3u: {
            for (var k=0u; k<plane; k++) { v+=a[c*plane+k]; }
            v/=f32(plane);
        }
        case 4u: { v=1.0/(1.0+exp(-a[i])); }
        case 5u: { v=a[i]*b[c]; }
        case 6u: { v=a[i]+b[i]; }
        case 7u: {
            let uv=max(vec2<f32>(f32(x),f32(y))*0.5-0.25,vec2<f32>(0.0));
            let u=u32(uv.x);
            let t=u32(uv.y);
            v=mix(mix(read_pixel(c,u,t),read_pixel(c,u+1u,t),fract(uv.x)),
                  mix(read_pixel(c,u,t+1u),read_pixel(c,u+1u,t+1u),fract(uv.x)),fract(uv.y));
        }
        default: { v=read_pixel(2u*(y%2u)+x%2u,x/2u,y/2u); }
    }
    output[i]=v;
}
