struct CameraUniform {
    origin: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    // x, y = projection scale (tan(fov/2) [* aspect for x]); z = near plane; w = far plane.
    params: vec4<f32>,
    // Eye-space viewmodel offset composed by the CPU (see renderer::viewmodel_offset_with_lag):
    //   x = along eye right, y = along eye up, z = along eye forward,
    //   w = viewmodel projection scale (viewmodel_fov vs default_fov), 0 = world scale.
    viewmodel_offset: vec4<f32>,
}

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light_uv: vec2<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) light_uv: vec2<f32>,
}

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(1) @binding(0) var base_texture: texture_2d<f32>;
@group(1) @binding(1) var base_sampler: sampler;
@group(1) @binding(2) var lightmap_texture: texture_2d<f32>;
@group(1) @binding(3) var lightmap_sampler: sampler;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    let relative = input.position - camera.origin.xyz;
    let depth = dot(relative, camera.forward.xyz);
    let horizontal = dot(relative, camera.right.xyz);
    let vertical = dot(relative, camera.up.xyz);
    let near_plane = camera.params.z;
    let far_plane = camera.params.w;
    let clip_z = depth * far_plane / (far_plane - near_plane) - near_plane * far_plane / (far_plane - near_plane);
    var output: VertexOutput;
    output.clip_position = vec4<f32>(
        horizontal / camera.params.x,
        vertical / camera.params.y,
        clip_z,
        depth
    );
    output.uv = input.uv;
    output.light_uv = input.light_uv;
    return output;
}


// CBaseViewModel::CalcViewModelView (game/shared/baseviewmodel_shared.cpp) places
// the viewmodel exactly at the player's eye: origin = EyePosition, angles = EyeAngles,
// with weapon bob / sway / recoil / lag added as an eye-space offset. Because the
// model axes (X forward, Y left, Z up) then line up with the camera axes, model
// space maps onto camera space directly:
//   X -> depth (in front of the eye), -Y -> screen right, Z -> screen up.
@vertex
fn vs_viewmodel_main(input: VertexInput) -> VertexOutput {
    let offset = camera.viewmodel_offset;
    // view.zNearViewmodel = 1 in Source (game/client/view.cpp): clamp geometry to
    // the near plane so parts of the model never clip through it.
    let depth = max(camera.params.z, input.position.x + offset.z);
    let horizontal = -input.position.y + offset.x;
    let vertical = input.position.z + offset.y;
    // Source renders the viewmodel with viewmodel_fov (54, game/client/view.cpp)
    // against default_fov (75, hl2_clientmode.cpp). Both FOVs pass through the same
    // tan-linear aspect conversion (ScaleFOVByWidthRatio), so the relative viewmodel
    // magnification is tan(75/2) / tan(54/2) ~= 1.506, carried in offset.w.
    let fov_scale = select(1.0, offset.w, offset.w > 0.0);
    let near_plane = camera.params.z;
    let far_plane = camera.params.w;
    let clip_z = depth * far_plane / (far_plane - near_plane) - near_plane * far_plane / (far_plane - near_plane);
    var output: VertexOutput;
    output.clip_position = vec4<f32>(
        horizontal * fov_scale / camera.params.x,
        vertical * fov_scale / camera.params.y,
        clip_z,
        depth
    );
    output.uv = input.uv;
    output.light_uv = vec2<f32>(-1.0, -1.0);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Base textures are uploaded as Rgba8UnormSrgb, so the hardware already decodes
    // sRGB -> linear on sample. Do not apply pow(2.2) here: that would decode twice.
    let albedo = textureSample(base_texture, base_sampler, input.uv);
    if albedo.a < 0.5 {
        discard;
    }
    // Faces without a lightmap carry light_uv = (-1, -1) and stay fullbright;
    // everything else samples the linear lightmap atlas (ColorRGBExp32 decoded
    // to 0..1 by TexLightToLinear in mathlib).
    var light = vec3<f32>(1.0, 1.0, 1.0);
    if input.light_uv.x >= 0.0 {
        light = textureSample(lightmap_texture, lightmap_sampler, input.light_uv).rgb;
    }
    return vec4<f32>(albedo.rgb * max(light, vec3<f32>(0.0)), albedo.a);
}

@fragment
fn fs_viewmodel_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Hardware sRGB decode, see fs_main.
    let albedo = textureSample(base_texture, base_sampler, input.uv);
    if albedo.a < 0.5 {
        discard;
    }
    let ambient = vec3<f32>(0.62, 0.62, 0.62);
    let key_light = vec3<f32>(0.28, 0.30, 0.34);
    return vec4<f32>(albedo.rgb * (ambient + key_light), albedo.a);
}

@vertex
fn sky_vs_main(input: VertexInput) -> VertexOutput {
    let direction = input.position;
    let depth = dot(direction, camera.forward.xyz);
    let horizontal = dot(direction, camera.right.xyz);
    let vertical = dot(direction, camera.up.xyz);
    var output: VertexOutput;
    output.clip_position = vec4<f32>(
        horizontal / camera.params.x,
        vertical / camera.params.y,
        depth,
        depth
    );
    output.uv = input.uv;
    output.light_uv = input.light_uv;
    return output;
}

@fragment
fn sky_fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(base_texture, base_sampler, input.uv);
}
