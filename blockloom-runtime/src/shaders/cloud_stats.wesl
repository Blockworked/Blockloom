@group(0) @binding(0) var depths:texture_2d<f32>;
@group(0) @binding(1) var<storage,read_write> result:vec4<f32>;
var<workgroup> counts:array<vec2<f32>,64>;
// An average for the profiler: a grid this fine settles it at any size.
const GRID=vec2<u32>(160u,90u);
@compute @workgroup_size(64)
fn measure(@builtin(local_invocation_index) lane:u32) {
    let size=textureDimensions(depths);let grid=min(size,GRID);let samples=grid.x*grid.y;
    var sum=vec2<f32>(0.0);
    for(var i=lane;i<samples;i+=64u){
        let at=(vec2<u32>(i%grid.x,i/grid.x)*2u+1u)*size/(grid*2u);
        sum+=textureLoad(depths,vec2<i32>(at),0).zw;
    }
    counts[lane]=sum;workgroupBarrier();
    if lane==0u {
        var total=vec2<f32>(0.0);
        for(var i=0u;i<64u;i++){total+=counts[i];}
        result=vec4<f32>(total/f32(samples),1.0,0.0);
    }
}
