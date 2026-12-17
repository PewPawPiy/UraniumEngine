use crate::bsp::{BspMap, BspModelInstance, BspSurface, BspVertex};
use crate::material::{fallback_texture, load_material, TextureImage};
use crate::mount::MountedFileSystem;
use crate::weapon::ViewModelAnimationState;
use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use wgpu::util::DeviceExt;
use source_mdl::{GeometryOptions, Pose, StudioModel};

static SCENE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct SceneData {
    pub id: u64,
    pub vertices: Vec<BspVertex>,
    pub indices: Vec<u32>,
    pub surfaces: Vec<BspSurface>,
    pub lightmap: TextureImage,
    pub skybox_vertices: Vec<BspVertex>,
    pub skybox_indices: Vec<u32>,
    pub skybox_surfaces: Vec<BspSurface>,
    pub textures: HashMap<String, TextureImage>,
    pub missing_textures: usize,
    pub missing_material_names: Vec<String>,
    pub material_errors: Vec<String>,
    pub loaded_model_instances: usize,
    pub model_errors: Vec<String>,
    pub viewmodels: HashMap<String, ViewModelGeometry>,
}

#[derive(Clone)]
pub struct ViewModelGeometry {
    pub vertices: Vec<BspVertex>,
    pub indices: Vec<u32>,
    pub surfaces: Vec<BspSurface>,
    pub model: Arc<StudioModel>,
    pub sequence_durations: HashMap<String, f32>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CameraUniform {
    origin: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    forward: [f32; 4],
    params: [f32; 4],
    /// Eye-space viewmodel offset (x = right, y = up, z = forward) and, in `w`,
    /// the viewmodel projection scale. See [`viewmodel_offset_with_lag`].
    pub viewmodel_offset: [f32; 4],
}

/// Source renders the viewmodel with `viewmodel_fov 54`
/// (game/client/view.cpp) against `default_fov 75`
/// (game/client/hl2/hl2_clientmode.cpp). Both FOVs pass through the same
/// tan-linear aspect conversion (`ScaleFOVByWidthRatio`), so the viewmodel's
/// magnification relative to the world is `tan(75/2) / tan(54/2)`.
pub const VIEWMODEL_FOV_SCALE: f32 = 1.505_964;

/// Composes the eye-space offset for the viewmodel shader, mirroring
/// `CBaseViewModel::CalcViewModelView` and `CalcViewModelLag`
/// (game/shared/baseviewmodel_shared.cpp):
///
/// * `offset` — weapon bob / sway / recoil produced by `BaseViewModel::render_offset`
///   (x = eye right, y = eye up, z = eye forward), the stand-in for
///   `CBaseCombatWeapon::AddViewmodelBob`;
/// * the pitch-dependent shift of `CalcViewModelLag`, which moves the viewmodel
///   `-pitch * 0.035` along forward, `-pitch * 0.03` along right and
///   `-pitch * 0.02` along up in degrees;
/// * `w` — [`VIEWMODEL_FOV_SCALE`], so the shader can render the viewmodel at
///   Source's dedicated viewmodel FOV.
///
/// Source's QAngle pitch is positive looking down (`AngleVectors` uses
/// `forward.z = -sin(pitch)`), while `Player::pitch` is positive looking up,
/// so the sign is flipped before applying the lag constants.
pub fn viewmodel_offset_with_lag(offset: [f32; 4], pitch: f32) -> [f32; 4] {
    let source_pitch = -pitch.to_degrees();
    [
        offset[0] - source_pitch * 0.03,
        offset[1] - source_pitch * 0.02,
        offset[2] - source_pitch * 0.035,
        VIEWMODEL_FOV_SCALE,
    ]
}

/// Trailing term of `CBaseViewModel::CalcViewModelLag`
/// (game/shared/baseviewmodel_shared.cpp): the viewmodel trails behind the
/// direction the player is looking. `last_facing` is the smoothed facing kept
/// between frames (`None` on the very first frame, which snaps it to the
/// current forward so the viewmodel does not jump).
///
/// Returns the eye-space offset `(right, up, forward)` to add to the viewmodel
/// offset, plus the updated smoothed facing. A non-positive `dt` matches
/// Source's `frametime == 0` branch: no shift and no state update.
pub fn viewmodel_lag_step(
    camera: &CameraUniform,
    last_facing: Option<[f32; 3]>,
    dt: f32,
) -> ([f32; 3], [f32; 3]) {
    let forward = [camera.forward[0], camera.forward[1], camera.forward[2]];
    let right = [camera.right[0], camera.right[1], camera.right[2]];
    let up = [camera.up[0], camera.up[1], camera.up[2]];
    let last = last_facing.unwrap_or(forward);
    let difference = [
        forward[0] - last[0],
        forward[1] - last[1],
        forward[2] - last[2],
    ];
    if dt <= 0.0 {
        return ([0.0; 3], last);
    }

    // The smoothed facing chases the current one, catching up faster on hard
    // turns (g_fMaxViewModelLag = 1.5 in baseviewmodel_shared.cpp).
    let length = (difference[0] * difference[0]
        + difference[1] * difference[1]
        + difference[2] * difference[2])
        .sqrt();
    let mut speed = 5.0f32;
    if length > 1.5 {
        speed *= length / 1.5;
    }
    let mut next = [
        last[0] + difference[0] * speed * dt,
        last[1] + difference[1] * speed * dt,
        last[2] + difference[2] * speed * dt,
    ];
    let next_length = (next[0] * next[0] + next[1] * next[1] + next[2] * next[2]).sqrt();
    if next_length > 1e-6 {
        next = [
            next[0] / next_length,
            next[1] / next_length,
            next[2] / next_length,
        ];
    }

    // origin += 5 * (-difference), resolved onto the eye axes.
    let lag = [
        -5.0 * difference[0],
        -5.0 * difference[1],
        -5.0 * difference[2],
    ];
    let offset = [
        lag[0] * right[0] + lag[1] * right[1] + lag[2] * right[2],
        lag[0] * up[0] + lag[1] * up[1] + lag[2] * up[2],
        lag[0] * forward[0] + lag[1] * forward[1] + lag[2] * forward[2],
    ];
    (offset, next)
}

struct GpuMaterial {
    bind_group: wgpu::BindGroup,
}

struct GpuViewModel {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    surfaces: Vec<BspSurface>,
    last_sequence_index: Option<usize>,
    last_frame: usize,
}

struct GpuScene {
    id: u64,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    surfaces: Vec<BspSurface>,
    skybox_vertex_buffer: wgpu::Buffer,
    skybox_index_buffer: wgpu::Buffer,
    skybox_surfaces: Vec<BspSurface>,
    materials: HashMap<String, GpuMaterial>,
    viewmodels: HashMap<String, GpuViewModel>,
}

struct GpuResources {
    pipeline: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    viewmodel_pipeline: wgpu::RenderPipeline,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    sky_sampler: wgpu::Sampler,
    lightmap_sampler: wgpu::Sampler,
    scene: Option<GpuScene>,
}

pub struct SceneCallback {
    pub scene: Arc<SceneData>,
    pub camera: CameraUniform,
    pub viewmodel: String,
    pub animation: ViewModelAnimationState,
}

impl Default for CameraUniform {
    fn default() -> Self {
        Self {
            origin: [0.0, 0.0, 0.0, 1.0],
            right: [0.0, -1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0, 0.0],
            forward: [1.0, 0.0, 0.0, 0.0],
            params: [1.0, 1.0, 1.0, 8192.0],
            viewmodel_offset: [0.0; 4],
        }
    }
}

pub fn build_scene(map: &BspMap, filesystem: &MountedFileSystem) -> SceneData {
    let mut vertices = map.mesh.vertices.clone();
    let mut grouped_indices = BTreeMap::<Option<String>, Vec<u32>>::new();
    for surface in &map.mesh.surfaces {
        let start = surface.first_index as usize;
        let end = start.saturating_add(surface.index_count as usize).min(map.mesh.indices.len());
        if start >= end { continue; }
        grouped_indices.entry(surface.material.clone()).or_default()
            .extend_from_slice(&map.mesh.indices[start..end]);
    }

    let mut instances = map.static_props.clone();
    for entity in &map.entities {
        if entity.classname.eq_ignore_ascii_case("prop_static") { continue; }
        let Some(model_path) = entity.model.as_deref() else { continue; };
        if !model_path.to_ascii_lowercase().ends_with(".mdl") { continue; }
        let Some(origin) = entity.origin.as_deref().and_then(parse_source_vector3) else { continue; };
        let angles = entity.angles.as_deref().and_then(parse_source_vector3).unwrap_or_else(|| {
            [0.0, entity.angle.as_deref().and_then(|value| value.parse::<f32>().ok()).unwrap_or(0.0), 0.0]
        });
        instances.push(BspModelInstance {
            model: model_path.to_owned(),
            origin,
            angles,
            skin: entity.skin.unwrap_or(0).max(0) as usize,
            scale: entity.scale.unwrap_or(1.0).clamp(0.01, 100.0),
        });
    }

    let mut model_cache = HashMap::<String, StudioModel>::new();
    let mut geometry_cache = HashMap::<(String, usize), source_mdl::Geometry>::new();
    let mut failed_models = BTreeSet::<String>::new();
    let mut rendered_models = 0usize;
    let mut model_errors = Vec::new();
    let mut total_model_vertices = 0usize;
    for instance in instances.iter().take(20_000) {
        let model_path = normalize_model_path(&instance.model);
        let lower_path = model_path.to_ascii_lowercase();
        if failed_models.contains(&lower_path) { continue; }
        if !model_cache.contains_key(&lower_path) {
            let mdl_bytes = match filesystem.read_file(&model_path) {
                Ok(data) => data,
                Err(error) => { model_errors.push(format!("{}: {error}", instance.model)); failed_models.insert(lower_path.clone()); continue; }
            };
            let base = model_path[..model_path.len().saturating_sub(4)].to_owned();
            let vvd_path = format!("{base}.vvd");
            let vvd_bytes = match filesystem.read_file(&vvd_path) {
                Ok(data) => data,
                Err(error) => { model_errors.push(format!("{}: не найден VVD ({error})", instance.model)); failed_models.insert(lower_path.clone()); continue; }
            };
            let vtx_bytes = [
                format!("{base}.dx90.vtx"),
                format!("{base}.dx80.vtx"),
                format!("{base}.sw.vtx"),
                format!("{base}.vtx"),
            ].into_iter().find_map(|path| filesystem.read_file(&path).ok());
            let Some(vtx_bytes) = vtx_bytes else {
                model_errors.push(format!("{}: не найден ни .dx90.vtx, ни .dx80.vtx, ни .sw.vtx, ни .vtx", instance.model));
                failed_models.insert(lower_path.clone());
                continue;
            };
            match StudioModel::from_bytes(&mdl_bytes, &vvd_bytes, &vtx_bytes) {
                Ok(model) => { model_cache.insert(lower_path.clone(), model); }
                Err(error) => { model_errors.push(format!("{}: ошибка MDL/VVD/VTX: {error}", instance.model)); failed_models.insert(lower_path.clone()); continue; }
            }
        }
        let Some(model) = model_cache.get(&lower_path) else { continue; };

        let geometry_key = (lower_path.clone(), instance.skin);
        if !geometry_cache.contains_key(&geometry_key) {
            let options = GeometryOptions { lod: 0, skin: instance.skin, ..Default::default() };
            match model.geometry(&options) {
                Ok(geometry) => { geometry_cache.insert(geometry_key.clone(), geometry.into_ccw()); }
                Err(error) => { model_errors.push(format!("{}: геометрия не построена: {error}", instance.model)); continue; }
            }
        }
        let Some(geometry) = geometry_cache.get(&geometry_key) else { continue; };
        if geometry.vertices.is_empty() || geometry.meshes.is_empty() { continue; }
        if total_model_vertices.saturating_add(geometry.vertices.len()) > 4_000_000 {
            model_errors.push("Достигнут лимит в 4 млн вершин моделей. Остальные экземпляры пропущены.".to_owned());
            break;
        }
        let vertex_base = vertices.len() as u32;
        for vertex in &geometry.vertices {
            let local = [vertex.position[0] * instance.scale, vertex.position[1] * instance.scale, vertex.position[2] * instance.scale];
            let rotated = rotate_source_angles(local, instance.angles);
            vertices.push(BspVertex {
                position: [
                    rotated[0] + instance.origin[0],
                    rotated[1] + instance.origin[1],
                    rotated[2] + instance.origin[2],
                ],
                uv: vertex.uv,
                light_uv: [-1.0, -1.0],
            });
        }
        total_model_vertices += geometry.vertices.len();
        for mesh in &geometry.meshes {
            if mesh.indices.is_empty() { continue; }
            let material = mesh.material.path_candidates.first().cloned()
                .filter(|value| !value.trim().is_empty());
            let output = grouped_indices.entry(material).or_default();
            output.extend(mesh.indices.iter().filter_map(|index| {
                if (*index as usize) < geometry.vertices.len() {
                    Some(vertex_base.saturating_add(*index))
                } else { None }
            }));
        }
        rendered_models += 1;
    }
    if instances.len() > 20_000 {
        model_errors.push(format!("На карте {} экземпляров моделей. Обработаны первые 20000.", instances.len()));
    }

    let mut viewmodels = HashMap::new();
    load_viewmodels(filesystem, &mut viewmodels, &mut model_errors);

    let material_names = grouped_indices.keys().filter_map(|name| name.clone())
        .chain(viewmodels.values().flat_map(|model| model.surfaces.iter().filter_map(|surface| surface.material.clone())))
        .chain(map.sky_name.iter().flat_map(|sky| ["bk", "dn", "ft", "lf", "rt", "up"].into_iter().map(move |suffix| format!("skybox/{sky}{suffix}"))))
        .collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let loaded = material_names.par_iter().map(|name| {
        let image = load_material(filesystem, name);
        (name.clone(), image)
    }).collect::<Vec<_>>();
    let mut textures = HashMap::with_capacity(loaded.len() + 1);
    let mut missing_material_names = Vec::new();
    let mut material_errors = Vec::new();
    for (name, image) in loaded {
        match image {
            Ok(image) => { textures.insert(name, image); }
            Err(error) => {
                missing_material_names.push(name.clone());
                material_errors.push(format!("{name}: {error}"));
            }
        }
    }

    let mut indices = Vec::new();
    let mut surfaces = Vec::with_capacity(grouped_indices.len());
    for (material, group_indices) in grouped_indices {
        if group_indices.is_empty() { continue; }
        let first_index = indices.len() as u32;
        let index_count = group_indices.len() as u32;
        indices.extend(group_indices);
        surfaces.push(BspSurface { first_index, index_count, material });
    }

    let sky_faces = ["bk", "dn", "ft", "lf", "rt", "up"];
    let sky_name = map.sky_name.as_deref().unwrap_or("").trim();
    let loaded_sky = if sky_name.is_empty() { Vec::new() } else {
        sky_faces.par_iter().map(|suffix| {
            let material = format!("skybox/{sky_name}{suffix}");
            let image = load_material(filesystem, &material).or_else(|_| {
                let hdr_material = if sky_name.ends_with("_hdr") { material.clone() } else { format!("skybox/{sky_name}_hdr{suffix}") };
                load_material(filesystem, &hdr_material)
            });
            (format!("__sky_{suffix}"), image)
        }).collect::<Vec<_>>()
    };
    let mut skybox_surfaces = Vec::new();
    for (key, result) in loaded_sky {
        match result {
            Ok(image) => {
                textures.insert(key.clone(), image);
                skybox_surfaces.push(BspSurface { first_index: 0, index_count: 6, material: Some(key) });
            }
            Err(error) => {
                material_errors.push(format!("{}: {error}", key));
                missing_material_names.push(key);
            }
        }
    }
    let (skybox_vertices, skybox_indices, skybox_surfaces) = build_skybox_geometry(skybox_surfaces);
    let lightmap = map.mesh.lightmap.as_ref().map(|lightmap| TextureImage {
        width: lightmap.width,
        height: lightmap.height,
        pixels: lightmap.pixels.clone(),
    }).unwrap_or_else(white_lightmap);
    textures.insert("__fallback".to_owned(), fallback_texture());
    SceneData {
        id: SCENE_ID.fetch_add(1, Ordering::Relaxed),
        vertices,
        indices,
        surfaces,
        lightmap,
        skybox_vertices,
        skybox_indices,
        skybox_surfaces,
        textures,
        missing_textures: missing_material_names.len(),
        missing_material_names,
        material_errors,
        loaded_model_instances: rendered_models,
        model_errors,
        viewmodels,
    }
}

fn load_viewmodels(
    filesystem: &MountedFileSystem,
    output: &mut HashMap<String, ViewModelGeometry>,
    errors: &mut Vec<String>,
) {
    let specs = [
        ("hands", "src/models/weapons/v_hands.mdl"),
        ("pistol", "src/models/weapons/v_Pistol.mdl"),
        ("357", "src/models/weapons/v_357.mdl"),
        ("smg1", "src/models/weapons/v_smg1.mdl"),
        ("crowbar", "src/models/weapons/v_crowbar.mdl"),
        ("ar2", "src/models/weapons/v_irifle.mdl"),
        ("shotgun", "src/models/weapons/v_shotgun.mdl"),
        ("crossbow", "src/models/weapons/v_crossbow.mdl"),
        ("rpg", "src/models/weapons/v_rpg.mdl"),
        ("bugbait", "src/models/weapons/v_bugbait.mdl"),
        ("grenade", "src/models/weapons/v_Grenade.mdl"),
        ("physcannon", "src/models/weapons/v_physcannon.mdl"),
        ("ar3", "src/models/weapons/v_ar3.mdl"),
        ("gauss", "src/models/weapons/v_gauss.mdl"),
        ("stunbaton", "src/models/weapons/v_stunbaton.mdl"),
        ("stunstick", "src/models/weapons/v_stunstick.mdl"),
        ("superphyscannon", "src/models/weapons/v_superphyscannon.mdl"),
    ];

    for (name, requested_path) in specs {
        let (mdl_path, mdl_bytes) = match read_model_asset(filesystem, requested_path) {
            Ok(value) => value,
            Err(error) => {
                if name == "hands" || name == "pistol" || name == "357" || name == "smg1" {
                    errors.push(format!("viewmodel {name}: {error}"));
                }
                continue;
            }
        };
        let base = mdl_path[..mdl_path.len().saturating_sub(4)].to_owned();
        let vvd_bytes = match read_model_sidecar(filesystem, &base, ".vvd") {
            Ok(bytes) => bytes,
            Err(error) => {
                errors.push(format!("viewmodel {name}: не найден VVD ({error})"));
                continue;
            }
        };
        let vtx_bytes = [".dx90.vtx", ".dx80.vtx", ".sw.vtx", ".vtx"]
            .into_iter()
            .find_map(|extension| read_model_sidecar(filesystem, &base, extension).ok());
        let Some(vtx_bytes) = vtx_bytes else {
            errors.push(format!("viewmodel {name}: не найден DX90/DX80/SW VTX"));
            continue;
        };
        let model = match StudioModel::from_bytes(&mdl_bytes, &vvd_bytes, &vtx_bytes) {
            Ok(model) => model,
            Err(error) => {
                errors.push(format!("viewmodel {name}: ошибка MDL/VVD/VTX: {error}"));
                continue;
            }
        };
        let mdl = model.mdl();
        let idle_sequence = ["idle", "idle01", "IR_idle", "idle1", "idle02"]
            .into_iter()
            .find_map(|name| mdl.sequence_by_name(name));
        let skinning = idle_sequence
            .map(|sequence| {
                let mut pose = Pose::rest(mdl);
                let parameters = mdl.default_pose_parameters();
                pose.accumulate(mdl, sequence, 0.0, 1.0, &parameters);

                let mut palette = vec![[[0.0_f32; 4]; 3]; mdl.bones.len()];
                pose.skinning_into(mdl, &mut palette);
                palette
            })
            .unwrap_or_default();
        let sequence_durations = mdl.sequences.iter().filter_map(|sequence| {
            let animation = sequence.animations.first().and_then(|index| mdl.animations.get(*index))?;
            let fps = if animation.fps.is_finite() && animation.fps > 0.0 { animation.fps } else { 30.0 };
            let frame_count = animation.frame_count.max(1);
            let duration = ((frame_count.saturating_sub(1)) as f32 / fps).max(0.04);
            Some((sequence.name.to_ascii_lowercase(), duration))
        }).collect::<HashMap<_, _>>();
        let geometry = match model.geometry(&GeometryOptions {
            lod: 0,
            skin: 0,
            skinning,
            ..Default::default()
        }) {
            Ok(geometry) => geometry.into_ccw(),
            Err(error) => {
                errors.push(format!("viewmodel {name}: геометрия не построена: {error}"));
                continue;
            }
        };
        if geometry.vertices.is_empty() || geometry.meshes.is_empty() {
            errors.push(format!("viewmodel {name}: модель не содержит отображаемой геометрии"));
            continue;
        }
        let vertices = geometry.vertices.iter().map(|vertex| BspVertex {
            position: vertex.position,
            uv: vertex.uv,
            light_uv: [-1.0, -1.0],
        }).collect::<Vec<_>>();
        let mut grouped = BTreeMap::<Option<String>, Vec<u32>>::new();
        for mesh in &geometry.meshes {
            let material = mesh.material.path_candidates.iter()
                .find(|candidate| !candidate.trim().is_empty())
                .cloned();
            let indices = grouped.entry(material).or_default();
            indices.extend(mesh.indices.iter().filter_map(|index| {
                ((*index as usize) < vertices.len()).then_some(*index)
            }));
        }
        let mut indices = Vec::new();
        let mut surfaces = Vec::new();
        for (material, mesh_indices) in grouped {
            if mesh_indices.is_empty() { continue; }
            let first_index = indices.len() as u32;
            let index_count = mesh_indices.len() as u32;
            indices.extend(mesh_indices);
            surfaces.push(BspSurface { first_index, index_count, material });
        }
        if !indices.is_empty() {
            output.insert(name.to_owned(), ViewModelGeometry {
                vertices,
                indices,
                surfaces,
                model: Arc::new(model),
                sequence_durations,
            });
        }
    }
}

fn viewmodel_frame_position(
    model: &StudioModel,
    animation: &ViewModelAnimationState,
) -> Option<(usize, usize)> {
    let mdl = model.mdl();
    let sequence_index = mdl.sequence_by_name(&animation.sequence).or_else(|| {
        ["idle", "idle01", "IR_idle", "idle1", "idle02"]
            .into_iter()
            .find_map(|name| mdl.sequence_by_name(name))
    })?;
    let sequence = mdl.sequences.get(sequence_index)?;
    let animation_index = *sequence.animations.first()?;
    let animation_data = mdl.animations.get(animation_index)?;
    let frame_count = animation_data.frame_count.max(1);
    let fps = if animation_data.fps.is_finite() && animation_data.fps > 0.0 {
        animation_data.fps
    } else {
        30.0
    };
    let duration = ((frame_count.saturating_sub(1)) as f32 / fps).max(0.04);
    let elapsed = if animation.looping {
        animation.elapsed.rem_euclid(duration)
    } else {
        animation.elapsed.clamp(0.0, duration)
    };
    let frame_index = ((elapsed * fps).round() as usize).min(frame_count - 1);
    Some((sequence_index, frame_index))
}

fn build_viewmodel_frame(
    model: &StudioModel,
    sequence_index: usize,
    frame_index: usize,
) -> Option<Vec<BspVertex>> {
    let mdl = model.mdl();
    let sequence = mdl.sequences.get(sequence_index)?;
    let animation_index = *sequence.animations.first()?;
    let animation = mdl.animations.get(animation_index)?;
    let frame_count = animation.frame_count.max(1);
    let fps = if animation.fps.is_finite() && animation.fps > 0.0 {
        animation.fps
    } else {
        30.0
    };

    let elapsed = frame_index.min(frame_count - 1) as f32 / fps;
    let cycle_rate = mdl.cycle_rate(sequence_index, &[]);
    let cycle = if cycle_rate.is_finite() && cycle_rate > 0.0 {
        elapsed * cycle_rate
    } else if frame_count > 1 {
        frame_index.min(frame_count - 1) as f32 / (frame_count - 1) as f32
    } else {
        0.0
    };

    let parameters = mdl.default_pose_parameters();
    let mut pose = Pose::rest(mdl);
    pose.accumulate(mdl, sequence_index, cycle, 1.0, &parameters);

    let mut skinning = vec![[[0.0_f32; 4]; 3]; mdl.bones.len()];
    pose.skinning_into(mdl, &mut skinning);

    let geometry = model.geometry(&GeometryOptions {
        lod: 0,
        skin: 0,
        skinning,
        ..Default::default()
    }).ok()?;
    let vertices = geometry.vertices.iter().map(|vertex| BspVertex {
        position: vertex.position,
        uv: vertex.uv,
        light_uv: [-1.0, -1.0],
    }).collect::<Vec<_>>();
    Some(vertices)
}

fn read_model_asset(filesystem: &MountedFileSystem, requested_path: &str) -> Result<(String, Vec<u8>), String> {
    let normalized = requested_path.replace('\\', "/");
    let mut candidates = vec![normalized.clone()];
    if let Some(stripped) = normalized.strip_prefix("src/") {
        candidates.push(stripped.to_owned());
    }
    if let Some(stripped) = normalized.strip_prefix("src/models/") {
        candidates.push(format!("models/{stripped}"));
    }
    let mut last_error = String::new();
    for candidate in candidates {
        match filesystem.read_file(&candidate) {
            Ok(bytes) => return Ok((candidate, bytes)),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

fn read_model_sidecar(filesystem: &MountedFileSystem, base: &str, extension: &str) -> Result<Vec<u8>, String> {
    let mut bases = vec![base.to_owned()];
    if let Some(stripped) = base.strip_prefix("src/models/") {
        bases.push(format!("models/{stripped}"));
    } else if let Some(stripped) = base.strip_prefix("src/") {
        bases.push(stripped.to_owned());
    }
    let mut last_error = String::new();
    for candidate in bases {
        let path = format!("{candidate}{extension}");
        match filesystem.read_file(&path) {
            Ok(bytes) => return Ok(bytes),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

fn normalize_model_path(value: &str) -> String {
    let mut path = value.trim().replace('\\', "/").trim_start_matches('/').to_owned();
    if !path.to_ascii_lowercase().starts_with("models/") && !path.contains(":/") {
        path = format!("models/{path}");
    }
    path
}

fn parse_source_vector3(value: &str) -> Option<[f32; 3]> {
    let mut values = value.split_whitespace().map(str::parse::<f32>);
    let result = [values.next()?.ok()?, values.next()?.ok()?, values.next()?.ok()?];
    result.iter().all(|value| value.is_finite()).then_some(result)
}

fn rotate_source_angles(position: [f32; 3], angles: [f32; 3]) -> [f32; 3] {
    let (pitch, yaw, roll) = (angles[0].to_radians(), angles[1].to_radians(), angles[2].to_radians());
    let (sr, cr) = roll.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let x1 = position[0];
    let y1 = position[1] * cr - position[2] * sr;
    let z1 = position[1] * sr + position[2] * cr;
    let x2 = x1 * cp + z1 * sp;
    let y2 = y1;
    let z2 = -x1 * sp + z1 * cp;
    [x2 * cy - y2 * sy, x2 * sy + y2 * cy, z2]
}

fn white_lightmap() -> TextureImage {
    TextureImage {
        width: 1,
        height: 1,
        pixels: vec![255, 255, 255, 255],
    }
}

fn build_skybox_geometry(surfaces: Vec<BspSurface>) -> (Vec<BspVertex>, Vec<u32>, Vec<BspSurface>) {
    let face_points: [(&str, [[f32; 3]; 4]); 6] = [
        ("bk", [[-1.0, -1.0, -1.0], [-1.0, 1.0, -1.0], [-1.0, 1.0, 1.0], [-1.0, -1.0, 1.0]]),
        ("dn", [[-1.0, 1.0, -1.0], [-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, 1.0, -1.0]]),
        ("ft", [[1.0, 1.0, -1.0], [1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [1.0, 1.0, 1.0]]),
        ("lf", [[-1.0, 1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]]),
        ("rt", [[1.0, -1.0, -1.0], [-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [1.0, -1.0, 1.0]]),
        ("up", [[1.0, 1.0, 1.0], [1.0, -1.0, 1.0], [-1.0, -1.0, 1.0], [-1.0, 1.0, 1.0]]),
    ];
    let mut vertices = Vec::with_capacity(surfaces.len() * 4);
    let mut indices = Vec::with_capacity(surfaces.len() * 6);
    let mut output_surfaces = Vec::with_capacity(surfaces.len());
    for surface in surfaces {
        let Some(key) = surface.material.as_deref() else {
            continue;
        };
        let Some(points) = face_points.iter().find_map(|(suffix, points)| key.ends_with(*suffix).then_some(points)) else {
            continue;
        };
        let first_index = indices.len() as u32;
        let base_vertex = vertices.len() as u32;
        let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        for index in 0..4 {
            vertices.push(BspVertex {
                position: points[index],
                uv: uvs[index],
                light_uv: [0.5, 0.5],
            });
        }
        indices.extend_from_slice(&[base_vertex, base_vertex + 1, base_vertex + 2, base_vertex, base_vertex + 2, base_vertex + 3]);
        output_surfaces.push(BspSurface {
            first_index,
            index_count: 6,
            material: Some(key.to_owned()),
        });
    }
    (vertices, indices, output_surfaces)
}

pub fn camera_from_player(player: &crate::player::Player, viewport: egui::Rect) -> CameraUniform {
    camera_from_transform(player.eye_position(), player.pitch, player.yaw, viewport)
}

pub fn camera_from_transform(origin: [f32; 3], pitch: f32, yaw: f32, viewport: egui::Rect) -> CameraUniform {
    let cos_pitch = pitch.cos();
    let forward = [cos_pitch * yaw.cos(), cos_pitch * yaw.sin(), pitch.sin()];
    let right = [yaw.sin(), -yaw.cos(), 0.0];
    let up = [-pitch.sin() * yaw.cos(), -pitch.sin() * yaw.sin(), cos_pitch];
    let aspect = (viewport.width() / viewport.height().max(1.0)).max(0.1);
    let tangent = (75.0f32.to_radians() * 0.5).tan();
    CameraUniform {
        origin: [origin[0], origin[1], origin[2], 1.0],
        right: [right[0], right[1], right[2], 0.0],
        up: [up[0], up[1], up[2], 0.0],
        forward: [forward[0], forward[1], forward[2], 0.0],
        params: [tangent * aspect, tangent, 1.0, 16384.0],
        viewmodel_offset: [0.0; 4],
    }
}

pub fn initialize(cc: &eframe::CreationContext<'_>) -> Result<(), String> {
    let render_state = cc.wgpu_render_state.as_ref().ok_or_else(|| "WGPU render state недоступен".to_owned())?;
    let device = &render_state.device;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("source-runtime-world-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("world.wgsl").into()),
    });
    let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("source-runtime-camera-layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(std::mem::size_of::<CameraUniform>() as u64),
            },
            count: None,
        }],
    });
    let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("source-runtime-material-layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("source-runtime-world-pipeline-layout"),
        bind_group_layouts: &[Some(&camera_layout), Some(&texture_layout)],
        immediate_size: 0,
    });
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x2];
    let vertex_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<BspVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    };
    let depth_format = egui_wgpu::depth_format_from_bits(24, 0).unwrap_or(wgpu::TextureFormat::Depth24Plus);
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("source-runtime-world-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(vertex_layout.clone())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: render_state.target_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("source-runtime-skybox-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("sky_vs_main"),
            buffers: &[Some(vertex_layout.clone())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("sky_fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: render_state.target_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    let viewmodel_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("source-runtime-viewmodel-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_viewmodel_main"),
            buffers: &[Some(vertex_layout)],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_viewmodel_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: render_state.target_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("source-runtime-camera-buffer"),
        contents: bytemuck::bytes_of(&CameraUniform::default()),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("source-runtime-camera-bind-group"),
        layout: &camera_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: camera_buffer.as_entire_binding(),
        }],
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("source-runtime-material-sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let sky_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("source-runtime-sky-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("source-runtime-lightmap-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });
    render_state.renderer.write().callback_resources.insert(GpuResources {
        pipeline,
        sky_pipeline,
        viewmodel_pipeline,
        camera_buffer,
        camera_bind_group,
        texture_layout,
        sampler,
        sky_sampler,
        lightmap_sampler,
        scene: None,
    });
    Ok(())
}

impl egui_wgpu::CallbackTrait for SceneCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(gpu) = resources.get_mut::<GpuResources>() else {
            return Vec::new();
        };
        if gpu.scene.as_ref().map(|scene| scene.id) != Some(self.scene.id) {
            let uploaded = upload_scene(device, queue, gpu, &self.scene);
            gpu.scene = Some(uploaded);
        }
        queue.write_buffer(&gpu.camera_buffer, 0, bytemuck::bytes_of(&self.camera));

        if let Some(source_model) = self.scene.viewmodels.get(&self.viewmodel) {
            if let Some((sequence_index, frame_index)) = viewmodel_frame_position(
                &source_model.model,
                &self.animation,
            ) {
                let changed = gpu.scene.as_ref()
                    .and_then(|gpu_scene| gpu_scene.viewmodels.get(&self.viewmodel))
                    .map(|viewmodel| {
                        viewmodel.last_sequence_index != Some(sequence_index)
                            || viewmodel.last_frame != frame_index
                    })
                    .unwrap_or(false);
                if changed {
                    if let Some(vertices) = build_viewmodel_frame(
                        &source_model.model,
                        sequence_index,
                        frame_index,
                    ) {
                        if vertices.len() == source_model.vertices.len() {
                            if let Some(gpu_scene) = gpu.scene.as_mut() {
                                if let Some(viewmodel) = gpu_scene.viewmodels.get_mut(&self.viewmodel) {
                                    queue.write_buffer(
                                        &viewmodel.vertex_buffer,
                                        0,
                                        bytemuck::cast_slice(&vertices),
                                    );
                                    viewmodel.last_sequence_index = Some(sequence_index);
                                    viewmodel.last_frame = frame_index;
                                }
                            }
                        }
                    }
                }
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(gpu) = resources.get::<GpuResources>() else {
            return;
        };
        let Some(scene) = gpu.scene.as_ref() else {
            return;
        };
        render_pass.set_bind_group(0, &gpu.camera_bind_group, &[]);
        if !scene.skybox_surfaces.is_empty() && !self.scene.skybox_indices.is_empty() {
            render_pass.set_pipeline(&gpu.sky_pipeline);
            render_pass.set_vertex_buffer(0, scene.skybox_vertex_buffer.slice(..));
            render_pass.set_index_buffer(scene.skybox_index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            for surface in &scene.skybox_surfaces {
                if surface.index_count == 0 {
                    continue;
                }
                let texture_key = surface.material.as_deref().unwrap_or("__fallback");
                let material = scene.materials.get(texture_key)
                    .or_else(|| scene.materials.get("__fallback"));
                if let Some(material) = material {
                    render_pass.set_bind_group(1, &material.bind_group, &[]);
                    render_pass.draw_indexed(surface.first_index..surface.first_index + surface.index_count, 0, 0..1);
                }
            }
        }
        if !scene.surfaces.is_empty() && !self.scene.indices.is_empty() {
            render_pass.set_pipeline(&gpu.pipeline);
            render_pass.set_vertex_buffer(0, scene.vertex_buffer.slice(..));
            render_pass.set_index_buffer(scene.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            for surface in &scene.surfaces {
                if surface.index_count == 0 {
                    continue;
                }
                let texture_key = surface.material.as_deref().unwrap_or("__fallback");
                let material = scene.materials.get(texture_key)
                    .or_else(|| scene.materials.get("__fallback"));
                if let Some(material) = material {
                    render_pass.set_bind_group(1, &material.bind_group, &[]);
                    render_pass.draw_indexed(surface.first_index..surface.first_index + surface.index_count, 0, 0..1);
                }
            }
        }
        if let Some(viewmodel) = scene.viewmodels.get(&self.viewmodel) {
            render_pass.set_pipeline(&gpu.viewmodel_pipeline);
            render_pass.set_vertex_buffer(0, viewmodel.vertex_buffer.slice(..));
            render_pass.set_index_buffer(viewmodel.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            for surface in &viewmodel.surfaces {
                if surface.index_count == 0 { continue; }
                let texture_key = surface.material.as_deref().unwrap_or("__fallback");
                let material = scene.materials.get(texture_key).or_else(|| scene.materials.get("__fallback"));
                if let Some(material) = material {
                    render_pass.set_bind_group(1, &material.bind_group, &[]);
                    render_pass.draw_indexed(surface.first_index..surface.first_index + surface.index_count, 0, 0..1);
                }
            }
        }
    }
}

fn upload_scene(device: &wgpu::Device, queue: &wgpu::Queue, resources: &GpuResources, scene: &SceneData) -> GpuScene {
    let empty_vertex = [BspVertex::default()];
    let empty_index = [0u32];
    let vertex_bytes = if scene.vertices.is_empty() { bytemuck::cast_slice(&empty_vertex) } else { bytemuck::cast_slice(&scene.vertices) };
    let index_bytes = if scene.indices.is_empty() { bytemuck::cast_slice(&empty_index) } else { bytemuck::cast_slice(&scene.indices) };
    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("source-runtime-world-vertices"),
        contents: vertex_bytes,
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("source-runtime-world-indices"),
        contents: index_bytes,
        usage: wgpu::BufferUsages::INDEX,
    });
    let lightmap_image = sanitize_image(&scene.lightmap);
    let lightmap_texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("source-runtime-lightmap-atlas"),
            size: wgpu::Extent3d {
                width: lightmap_image.width,
                height: lightmap_image.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &lightmap_image.pixels,
    );
    let lightmap_view = lightmap_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let sky_empty_vertex = [BspVertex::default()];
    let sky_empty_index = [0u32];
    let sky_vertex_bytes = if scene.skybox_vertices.is_empty() { bytemuck::cast_slice(&sky_empty_vertex) } else { bytemuck::cast_slice(&scene.skybox_vertices) };
    let sky_index_bytes = if scene.skybox_indices.is_empty() { bytemuck::cast_slice(&sky_empty_index) } else { bytemuck::cast_slice(&scene.skybox_indices) };
    let skybox_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("source-runtime-skybox-vertices"),
        contents: sky_vertex_bytes,
        usage: wgpu::BufferUsages::VERTEX,
    });
    let skybox_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("source-runtime-skybox-indices"),
        contents: sky_index_bytes,
        usage: wgpu::BufferUsages::INDEX,
    });
    let materials = scene.textures.iter().map(|(name, image)| {
        let image = sanitize_image(image);
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some(name.as_str()),
                size: wgpu::Extent3d {
                    width: image.width,
                    height: image.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &image.pixels,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("source-runtime-material-bind-group"),
            layout: &resources.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(if name.starts_with("__sky_") {
                        &resources.sky_sampler
                    } else {
                        &resources.sampler
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&resources.lightmap_sampler),
                },
            ],
        });
        (name.clone(), GpuMaterial { bind_group })
    }).collect::<HashMap<_, _>>();
    let viewmodels = scene.viewmodels.iter().map(|(name, model)| {
        let view_vertices = if model.vertices.is_empty() { bytemuck::cast_slice(&empty_vertex) } else { bytemuck::cast_slice(&model.vertices) };
        let view_indices = if model.indices.is_empty() { bytemuck::cast_slice(&empty_index) } else { bytemuck::cast_slice(&model.indices) };
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("source-runtime-viewmodel-vertices"),
            contents: view_vertices,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("source-runtime-viewmodel-indices"),
            contents: view_indices,
            usage: wgpu::BufferUsages::INDEX,
        });
        (name.clone(), GpuViewModel {
            vertex_buffer,
            index_buffer,
            surfaces: model.surfaces.clone(),
            last_sequence_index: None,
            last_frame: usize::MAX,
        })
    }).collect::<HashMap<_, _>>();
    GpuScene {
        id: scene.id,
        vertex_buffer,
        index_buffer,
        surfaces: scene.surfaces.clone(),
        skybox_vertex_buffer,
        skybox_index_buffer,
        skybox_surfaces: scene.skybox_surfaces.clone(),
        materials,
        viewmodels,
    }
}

fn sanitize_image(image: &TextureImage) -> TextureImage {
    let valid_size = image.width > 0
        && image.height > 0
        && image.width <= 16384
        && image.height <= 16384
        && image.pixels.len() == image.width as usize * image.height as usize * 4;
    if valid_size {
        image.clone()
    } else {
        fallback_texture()
    }
}
