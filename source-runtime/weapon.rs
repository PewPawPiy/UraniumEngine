use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FireMode {
    SemiAutomatic,
    Automatic,
    Melee,
    Projectile,
    Utility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReloadStyle {
    None,
    Magazine,
    SingleShell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ViewModelActivity {
    Draw,
    DrawEmpty,
    #[default]
    Idle,
    Fire,
    FireLast,
    FireAimed,
    FireLastAimed,
    AimIdle,
    Secondary,
    Reload,
    ReloadEmpty,
    ReloadStart,
    ReloadInsert,
    ReloadFinish,
    DryFire,
    Holster,
    Walk,
    Sprint,
    SprintStart,
    SprintEnd,
    LoweredIdle,
    Lower,
    Raise,
    Fidget,
    Inspect,
    InspectAlt,
    InspectStop,
    InspectAltStop,
    MeleeMiss,
    MeleeHit,
    MeleeKill,
    Pump,
    Pullback,
    Throw,
    Roll,
    Lob,
    Charge,
    ChargeIdle,
    Overheat,
}

#[derive(Clone, Debug)]
pub struct WeaponDefinition {
    pub id: &'static str,
    pub display_name: &'static str,
    pub view_model: &'static str,
    pub mode: FireMode,
    pub clip_size: i32,
    pub reserve_ammo: i32,
    pub damage: f32,
    pub fire_interval: f32,
    pub reload_time: f32,
    pub reload_style: ReloadStyle,
    pub pellets: u8,
    pub spread_degrees: f32,
    pub ammo_name: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct BaseViewModel {
    pub model: String,
    pub activity: ViewModelActivity,
    pub sequence: String,
    pub sequence_time: f32,
    pub sequence_duration: f32,
    pub sequence_elapsed: f32,
    pub looping: bool,
    pub bob_time: f32,
    pub sway: [f32; 2],
    pub bob: [f32; 2],
    pub recoil: f32,
    pub animation_variant: u32,
}

impl BaseViewModel {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_owned(),
            activity: ViewModelActivity::Idle,
            sequence: "idle".to_owned(),
            sequence_time: 0.0,
            sequence_duration: 0.8,
            sequence_elapsed: 0.0,
            looping: true,
            bob_time: 0.0,
            sway: [0.0; 2],
            bob: [0.0; 2],
            recoil: 0.0,
            animation_variant: 0,
        }
    }

    pub fn play(
        &mut self,
        activity: ViewModelActivity,
        sequence: String,
        duration: f32,
        looping: bool,
    ) {
        self.activity = activity;
        self.sequence = sequence;
        self.sequence_duration = duration.max(0.04);
        self.sequence_elapsed = 0.0;
        self.sequence_time = self.sequence_duration;
        self.looping = looping;
        self.animation_variant = self.animation_variant.wrapping_add(1);
    }

    pub fn update(&mut self, dt: f32, movement: f32, mouse: [f32; 2]) -> bool {
        let dt = dt.clamp(0.0, 0.05);
        if self.looping {
            self.sequence_elapsed = (self.sequence_elapsed + dt).rem_euclid(self.sequence_duration);
            self.sequence_time = self.sequence_duration;
        } else {
            self.sequence_elapsed = (self.sequence_elapsed + dt).min(self.sequence_duration);
            self.sequence_time = (self.sequence_duration - self.sequence_elapsed).max(0.0);
        }

        self.bob_time += dt * (1.5 + movement.min(400.0) * 0.012);
        let blend = (dt * 12.0).clamp(0.0, 1.0);
        self.sway[0] += (mouse[0].clamp(-24.0, 24.0) - self.sway[0]) * blend;
        self.sway[1] += (mouse[1].clamp(-24.0, 24.0) - self.sway[1]) * blend;

        let movement_amount = (movement / 320.0).clamp(0.0, 1.0);
        let bob_scale = movement_amount * if self.activity == ViewModelActivity::Sprint { 1.0 } else { 0.55 };
        self.bob[0] = (self.bob_time * 5.2).sin() * bob_scale * 1.05;
        self.bob[1] = (self.bob_time * 10.4).cos().abs() * bob_scale * 1.2;
        self.recoil = (self.recoil - dt * 5.0).max(0.0);

        !self.looping && self.sequence_elapsed >= self.sequence_duration
    }

    pub fn render_offset(&self) -> [f32; 4] {
        [
            self.bob[0] - self.sway[0] * 0.018,
            self.bob[1] + self.sway[1] * 0.014 - self.recoil * 0.7,
            self.recoil * 1.6,
            0.0,
        ]
    }

    pub fn render_state(&self) -> ViewModelAnimationState {
        ViewModelAnimationState {
            sequence: self.sequence.clone(),
            elapsed: self.sequence_elapsed,
            looping: self.looping,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ViewModelAnimationState {
    pub sequence: String,
    pub elapsed: f32,
    pub looping: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadState {
    None,
    Magazine,
    ShotgunStart,
    ShotgunInsert,
    ShotgunFinish,
}

#[derive(Clone, Debug)]
pub struct BaseCombatWeapon {
    pub definition: WeaponDefinition,
    pub clip: i32,
    pub reserve: i32,
    pub next_primary: f32,
    pub next_secondary: f32,
    pub reload_remaining: f32,
    pub deployed: bool,
    pub view_model: BaseViewModel,
    aiming: bool,
    reload_state: ReloadState,
    pending_pump: bool,
    pending_throw: bool,
    pending_charge: bool,
    pending_overheat: bool,
    heat: f32,
    overheated: bool,
    pending_movement: Option<ViewModelActivity>,
    idle_fidget_time: f32,
}

impl BaseCombatWeapon {
    fn new(definition: WeaponDefinition) -> Self {
        let model = definition.view_model.to_owned();
        Self {
            clip: definition.clip_size,
            reserve: definition.reserve_ammo,
            definition,
            next_primary: 0.0,
            next_secondary: 0.0,
            reload_remaining: 0.0,
            deployed: false,
            view_model: BaseViewModel::new(&model),
            aiming: false,
            reload_state: ReloadState::None,
            pending_pump: false,
            pending_throw: false,
            pending_charge: false,
            pending_overheat: false,
            heat: 0.0,
            overheated: false,
            pending_movement: None,
            idle_fidget_time: 4.0,
        }
    }

    pub fn has_ammo(&self) -> bool {
        self.definition.clip_size < 0 || self.clip > 0 || self.reserve > 0
    }

    fn finish_reload(&mut self) {
        if self.definition.clip_size <= 0 {
            return;
        }
        let amount = (self.definition.clip_size - self.clip).min(self.reserve);
        self.clip += amount;
        self.reserve -= amount;
    }

    fn insert_shell(&mut self) -> bool {
        if self.clip >= self.definition.clip_size || self.reserve <= 0 {
            return false;
        }
        self.clip += 1;
        self.reserve -= 1;
        true
    }
}

#[derive(Clone, Debug)]
pub struct BaseHLCombatWeapon {
    pub base: BaseCombatWeapon,
    pub lowered: bool,
    pub raise_time: f32,
    pub holster_time: f32,
}

#[derive(Clone, Debug)]
pub struct WeaponFireEvent {
    pub weapon: String,
    pub damage: f32,
    pub pellets: u8,
    pub spread_degrees: f32,
    pub projectile: bool,
    pub melee: bool,
    pub secondary: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WeaponMovement {
    pub walk: bool,
    pub sprint: bool,
    pub duck: bool,
}

pub type AnimationCatalog = HashMap<String, HashMap<String, f32>>;

#[derive(Clone, Debug)]
pub struct WeaponSystem {
    pub weapons: HashMap<String, BaseHLCombatWeapon>,
    pub active: String,
    pub view_model: BaseViewModel,
    pub last_event: Option<WeaponFireEvent>,
    pub elapsed: f32,
    animation_catalog: AnimationCatalog,
    pending_switch: Option<String>,
}

impl Default for WeaponSystem {
    fn default() -> Self {
        let definitions = [
            WeaponDefinition { id: "crowbar", display_name: "Монтировка", view_model: "crowbar", mode: FireMode::Melee, clip_size: -1, reserve_ammo: -1, damage: 25.0, fire_interval: 0.48, reload_time: 0.0, reload_style: ReloadStyle::None, pellets: 1, spread_degrees: 0.0, ammo_name: None },
            WeaponDefinition { id: "pistol", display_name: "9mm Pistol", view_model: "pistol", mode: FireMode::SemiAutomatic, clip_size: 18, reserve_ammo: 150, damage: 12.0, fire_interval: 0.22, reload_time: 1.0, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 1.5, ammo_name: Some("Pistol") },
            WeaponDefinition { id: "357", display_name: ".357 Magnum", view_model: "357", mode: FireMode::SemiAutomatic, clip_size: 6, reserve_ammo: 36, damage: 75.0, fire_interval: 0.75, reload_time: 1.4, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 0.2, ammo_name: Some("357") },
            WeaponDefinition { id: "smg1", display_name: "SMG1", view_model: "smg1", mode: FireMode::Automatic, clip_size: 45, reserve_ammo: 225, damage: 4.0, fire_interval: 0.075, reload_time: 1.35, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 3.0, ammo_name: Some("SMG1") },
            WeaponDefinition { id: "ar2", display_name: "AR2", view_model: "ar2", mode: FireMode::Automatic, clip_size: 30, reserve_ammo: 60, damage: 8.0, fire_interval: 0.1, reload_time: 1.5, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 2.0, ammo_name: Some("AR2") },
            WeaponDefinition { id: "shotgun", display_name: "Shotgun", view_model: "shotgun", mode: FireMode::SemiAutomatic, clip_size: 6, reserve_ammo: 30, damage: 8.0, fire_interval: 0.85, reload_time: 0.55, reload_style: ReloadStyle::SingleShell, pellets: 7, spread_degrees: 6.0, ammo_name: Some("Buckshot") },
            WeaponDefinition { id: "crossbow", display_name: "Crossbow", view_model: "crossbow", mode: FireMode::Projectile, clip_size: 1, reserve_ammo: 10, damage: 100.0, fire_interval: 1.0, reload_time: 1.2, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 0.0, ammo_name: Some("XBowBolt") },
            WeaponDefinition { id: "rpg", display_name: "RPG", view_model: "rpg", mode: FireMode::Projectile, clip_size: 1, reserve_ammo: 3, damage: 100.0, fire_interval: 1.2, reload_time: 1.4, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 0.0, ammo_name: Some("RPG_Rocket") },
            WeaponDefinition { id: "grenade", display_name: "Grenade", view_model: "grenade", mode: FireMode::Projectile, clip_size: 1, reserve_ammo: 5, damage: 100.0, fire_interval: 0.6, reload_time: 0.5, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 0.0, ammo_name: Some("Grenade") },
            WeaponDefinition { id: "bugbait", display_name: "Bugbait", view_model: "bugbait", mode: FireMode::Utility, clip_size: -1, reserve_ammo: -1, damage: 0.0, fire_interval: 0.5, reload_time: 0.0, reload_style: ReloadStyle::None, pellets: 1, spread_degrees: 0.0, ammo_name: None },
            WeaponDefinition { id: "physcannon", display_name: "Gravity Gun", view_model: "physcannon", mode: FireMode::Utility, clip_size: -1, reserve_ammo: -1, damage: 0.0, fire_interval: 0.2, reload_time: 0.0, reload_style: ReloadStyle::None, pellets: 1, spread_degrees: 0.0, ammo_name: None },
            WeaponDefinition { id: "ar3", display_name: "AR3", view_model: "ar3", mode: FireMode::Automatic, clip_size: 30, reserve_ammo: 90, damage: 9.0, fire_interval: 0.09, reload_time: 1.5, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 1.8, ammo_name: Some("AR3") },
            WeaponDefinition { id: "gauss", display_name: "Gauss Gun", view_model: "gauss", mode: FireMode::SemiAutomatic, clip_size: 100, reserve_ammo: 100, damage: 25.0, fire_interval: 0.15, reload_time: 1.6, reload_style: ReloadStyle::Magazine, pellets: 1, spread_degrees: 0.0, ammo_name: Some("Gauss") },
            WeaponDefinition { id: "stunbaton", display_name: "Stun Baton", view_model: "stunbaton", mode: FireMode::Melee, clip_size: -1, reserve_ammo: -1, damage: 20.0, fire_interval: 0.55, reload_time: 0.0, reload_style: ReloadStyle::None, pellets: 1, spread_degrees: 0.0, ammo_name: None },
            WeaponDefinition { id: "stunstick", display_name: "Stunstick", view_model: "stunstick", mode: FireMode::Melee, clip_size: -1, reserve_ammo: -1, damage: 20.0, fire_interval: 0.55, reload_time: 0.0, reload_style: ReloadStyle::None, pellets: 1, spread_degrees: 0.0, ammo_name: None },
            WeaponDefinition { id: "superphyscannon", display_name: "Super Gravity Gun", view_model: "superphyscannon", mode: FireMode::Utility, clip_size: -1, reserve_ammo: -1, damage: 0.0, fire_interval: 0.18, reload_time: 0.0, reload_style: ReloadStyle::None, pellets: 1, spread_degrees: 0.0, ammo_name: None },
        ];

        let mut weapons = HashMap::new();
        for definition in definitions {
            let id = definition.id.to_owned();
            weapons.insert(id, BaseHLCombatWeapon {
                base: BaseCombatWeapon::new(definition),
                lowered: false,
                raise_time: 0.0,
                holster_time: 0.0,
            });
        }

        let mut system = Self {
            weapons,
            active: String::new(),
            view_model: BaseViewModel::new("hands"),
            last_event: None,
            elapsed: 0.0,
            animation_catalog: HashMap::new(),
            pending_switch: None,
        };
        system.deploy("crowbar");
        system
    }
}

impl WeaponSystem {
    pub fn set_animation_catalog(&mut self, catalog: AnimationCatalog) {
        self.animation_catalog = catalog;
        if !self.active.is_empty() {
            if let Some(weapon) = self.weapons.get_mut(&self.active) {
                let empty = weapon.base.clip_size_uses_ammo() && weapon.base.clip <= 0;
                let activity = weapon.base.view_model.activity;
                play_weapon_animation(weapon, &self.animation_catalog, activity, empty);
                self.view_model = weapon.base.view_model.clone();
            }
        }
    }

    pub fn deploy(&mut self, id: &str) -> bool {
        if !self.weapons.contains_key(id) {
            return false;
        }
        if self.active == id {
            if self.pending_switch.take().is_some() {
                if let Some(current) = self.weapons.get_mut(id) {
                    current.base.pending_pump = false;
                    current.base.pending_throw = false;
                    current.base.pending_charge = false;
                    current.base.pending_overheat = current.base.overheated;
                    current.base.pending_movement = None;
                    current.base.aiming = false;
                    current.base.reload_state = ReloadState::None;
                    current.base.reload_remaining = 0.0;
                    let empty = current.base.clip_size_uses_ammo() && current.base.clip <= 0;
                    let activity = if empty { ViewModelActivity::DrawEmpty } else { ViewModelActivity::Draw };
                    play_weapon_animation(current, &self.animation_catalog, activity, empty);
                    self.view_model = current.base.view_model.clone();
                }
            }
            return true;
        }
        self.pending_switch = None;
        if self.active.is_empty() {
            self.active = id.to_owned();
            if let Some(weapon) = self.weapons.get_mut(id) {
                weapon.base.deployed = true;
                weapon.base.aiming = false;
                weapon.lowered = false;
                let empty = weapon.base.clip_size_uses_ammo() && weapon.base.clip <= 0;
                let activity = if empty { ViewModelActivity::DrawEmpty } else { ViewModelActivity::Draw };
                play_weapon_animation(weapon, &self.animation_catalog, activity, empty);
                self.view_model = weapon.base.view_model.clone();
            }
            return true;
        }
        if let Some(current) = self.weapons.get_mut(&self.active) {
            current.base.pending_pump = false;
            current.base.pending_throw = false;
            current.base.pending_charge = false;
            current.base.pending_overheat = current.base.overheated;
            current.base.pending_movement = None;
            current.base.aiming = false;
            current.base.reload_state = ReloadState::None;
            current.base.reload_remaining = 0.0;
            let empty = current.base.clip_size_uses_ammo() && current.base.clip <= 0;
            play_weapon_animation(current, &self.animation_catalog, ViewModelActivity::Holster, empty);
        }
        self.pending_switch = Some(id.to_owned());
        if let Some(current) = self.weapons.get(&self.active) {
            self.view_model = current.base.view_model.clone();
        }
        true
    }

    pub fn update(
        &mut self,
        dt: f32,
        fire_pressed: bool,
        fire_down: bool,
        reload_pressed: bool,
        movement: f32,
        mouse: [f32; 2],
    ) {
        self.update_with_input(
            dt,
            fire_pressed,
            fire_down,
            false,
            false,
            reload_pressed,
            false,
            false,
            false,
            false,
            movement,
            mouse,
            WeaponMovement::default(),
        );
    }

    pub fn update_with_input(
        &mut self,
        dt: f32,
        fire_pressed: bool,
        fire_down: bool,
        secondary_pressed: bool,
        _secondary_down: bool,
        reload_pressed: bool,
        inspect_pressed: bool,
        inspect_alt_pressed: bool,
        aim_pressed: bool,
        lower_pressed: bool,
        movement: f32,
        mouse: [f32; 2],
        movement_state: WeaponMovement,
    ) {
        let dt = dt.clamp(0.0, 0.05);
        self.elapsed += dt;
        self.last_event = None;

        let active_id = self.active.clone();
        if active_id.is_empty() {
            return;
        }

        if self.pending_switch.is_some() {
            let finished = if let Some(current) = self.weapons.get_mut(&active_id) {
                current.base.next_primary = (current.base.next_primary - dt).max(0.0);
                current.base.next_secondary = (current.base.next_secondary - dt).max(0.0);
                current.base.view_model.update(dt, movement, mouse)
            } else {
                false
            };
            let switch_ready = self.weapons.get(&active_id)
                .map(|w| finished && w.base.view_model.activity == ViewModelActivity::Holster)
                .unwrap_or(false);
            if switch_ready {
                if let Some(current) = self.weapons.get_mut(&active_id) {
                    current.base.deployed = false;
                    current.holster_time = self.elapsed;
                }
                if let Some(next_id) = self.pending_switch.take() {
                    self.active = next_id.clone();
                    if let Some(next) = self.weapons.get_mut(&next_id) {
                        next.base.deployed = true;
                        next.base.aiming = false;
                        next.lowered = false;
                        let empty = next.base.clip_size_uses_ammo() && next.base.clip <= 0;
                        let activity = if empty { ViewModelActivity::DrawEmpty } else { ViewModelActivity::Draw };
                        play_weapon_animation(next, &self.animation_catalog, activity, empty);
                        self.view_model = next.base.view_model.clone();
                    }
                }
            } else if let Some(current) = self.weapons.get(&active_id) {
                self.view_model = current.base.view_model.clone();
            }
            return;
        }

        let metadata = &self.animation_catalog;
        let Some(weapon) = self.weapons.get_mut(&active_id) else {
            return;
        };
        let base = &mut weapon.base;
        if !base.deployed {
            return;
        }

        base.next_primary = (base.next_primary - dt).max(0.0);
        base.next_secondary = (base.next_secondary - dt).max(0.0);
        base.reload_remaining = (base.reload_remaining - dt).max(0.0);
        base.idle_fidget_time = (base.idle_fidget_time - dt).max(0.0);
        let heat_cooling = if base.overheated { 28.0 } else { 9.0 };
        base.heat = (base.heat - dt * heat_cooling).max(0.0);
        if base.overheated && base.heat <= 25.0 {
            base.overheated = false;
        }

        let animation_finished = base.view_model.update(dt, movement, mouse);
        let mut action_finished = animation_finished;

        if animation_finished {
            match base.reload_state {
                ReloadState::Magazine => {
                    base.finish_reload();
                    base.reload_state = ReloadState::None;
                    base.reload_remaining = 0.0;
                }
                ReloadState::ShotgunStart => {
                    base.reload_state = ReloadState::ShotgunInsert;
                    play_base_animation(base, metadata, ViewModelActivity::ReloadInsert, false);
                    action_finished = false;
                }
                ReloadState::ShotgunInsert => {
                    let inserted = base.insert_shell();
                    if inserted && base.clip < base.definition.clip_size && base.reserve > 0 {
                        play_base_animation(base, metadata, ViewModelActivity::ReloadInsert, false);
                        action_finished = false;
                    } else {
                        base.reload_state = ReloadState::ShotgunFinish;
                        play_base_animation(base, metadata, ViewModelActivity::ReloadFinish, false);
                        action_finished = false;
                    }
                }
                ReloadState::ShotgunFinish => {
                    base.reload_state = ReloadState::None;
                    base.reload_remaining = 0.0;
                }
                ReloadState::None => {}
            }
        }

        if action_finished && base.reload_state == ReloadState::None {
            if base.pending_overheat {
                base.pending_overheat = false;
                play_base_animation(base, metadata, ViewModelActivity::Overheat, false);
                action_finished = false;
            } else if base.pending_charge {
                base.pending_charge = false;
                play_base_animation(base, metadata, ViewModelActivity::Charge, false);
                self.last_event = Some(WeaponFireEvent {
                    weapon: base.definition.id.to_owned(),
                    damage: base.definition.damage,
                    pellets: base.definition.pellets,
                    spread_degrees: base.definition.spread_degrees,
                    projectile: base.definition.mode == FireMode::Projectile,
                    melee: base.definition.mode == FireMode::Melee,
                    secondary: true,
                });
                action_finished = false;
            } else if base.pending_throw {
                base.pending_throw = false;
                play_base_animation(base, metadata, ViewModelActivity::Throw, false);
                action_finished = false;
            } else if base.pending_pump {
                base.pending_pump = false;
                play_base_animation(base, metadata, ViewModelActivity::Pump, false);
                action_finished = false;
            } else if let Some(next_movement) = base.pending_movement.take() {
                if matches!(next_movement, ViewModelActivity::InspectStop | ViewModelActivity::InspectAltStop) {
                    base.pending_movement = Some(ViewModelActivity::Idle);
                }
                play_base_animation(base, metadata, next_movement, true);
                action_finished = false;
            }
        }

        let busy = base.reload_state != ReloadState::None
            || (!base.view_model.looping && !action_finished);

        if !busy {
            if lower_pressed {
                weapon.lowered = !weapon.lowered;
                let activity = if weapon.lowered { ViewModelActivity::Lower } else { ViewModelActivity::Raise };
                base.pending_movement = Some(if weapon.lowered { ViewModelActivity::LoweredIdle } else { ViewModelActivity::Idle });
                play_base_animation(base, metadata, activity, false);
                action_finished = false;
            } else if aim_pressed {
                if weapon.lowered {
                    weapon.lowered = false;
                    base.aiming = true;
                    base.pending_movement = Some(ViewModelActivity::AimIdle);
                    play_base_animation(base, metadata, ViewModelActivity::Raise, false);
                } else {
                    base.aiming = !base.aiming;
                    let activity = if base.aiming { ViewModelActivity::AimIdle } else { ViewModelActivity::Idle };
                    play_base_animation(base, metadata, activity, base.clip == 0);
                }
                action_finished = false;
            } else if inspect_pressed || inspect_alt_pressed {
                let (activity, stop_activity) = if inspect_alt_pressed {
                    (ViewModelActivity::InspectAlt, ViewModelActivity::InspectAltStop)
                } else {
                    (ViewModelActivity::Inspect, ViewModelActivity::InspectStop)
                };
                base.pending_movement = Some(stop_activity);
                play_base_animation(base, metadata, activity, false);
                action_finished = false;
            } else if reload_pressed {
                start_reload(base, metadata);
                action_finished = false;
            }
        }

        let wants_primary = match base.definition.mode {
            FireMode::Automatic => fire_down,
            _ => fire_pressed,
        };
        let wants_secondary = secondary_pressed;

        let automatic_fire_cycle = base.definition.mode == FireMode::Automatic
            && matches!(base.view_model.activity, ViewModelActivity::Fire | ViewModelActivity::FireAimed)
            && base.clip != 0;
        let animation_ready = base.view_model.looping || action_finished || automatic_fire_cycle;
        let can_attack_primary = !weapon.lowered
            && !base.overheated
            && base.reload_state == ReloadState::None
            && animation_ready
            && base.next_primary <= 0.0;
        let can_attack_secondary = !weapon.lowered
            && base.reload_state == ReloadState::None
            && (base.view_model.looping || action_finished)
            && base.next_secondary <= 0.0;

        if can_attack_primary && wants_primary {
            if base.definition.clip_size > 0 && base.clip <= 0 {
                if base.reserve > 0 {
                    start_reload(base, metadata);
                } else {
                    play_base_animation(base, metadata, ViewModelActivity::DryFire, false);
                    base.next_primary = 0.25;
                }
            } else {
                let last_round = base.definition.clip_size > 0 && base.clip == 1;
                if base.definition.clip_size > 0 {
                    base.clip -= 1;
                }
                base.next_primary = base.definition.fire_interval;
                base.view_model.recoil = (base.view_model.recoil + 1.0).min(2.5);
                let model_id = base.definition.id;
                let activity = match base.definition.mode {
                    FireMode::Melee => ViewModelActivity::MeleeMiss,
                    _ if last_round && base.aiming => ViewModelActivity::FireLastAimed,
                    _ if last_round => ViewModelActivity::FireLast,
                    _ if base.aiming => ViewModelActivity::FireAimed,
                    _ => ViewModelActivity::Fire,
                };
                play_base_animation(base, metadata, activity, false);
                if model_id == "shotgun" {
                    base.pending_pump = true;
                }
                if model_id == "ar3" {
                    base.heat = (base.heat + 22.0).min(100.0);
                    if base.heat >= 100.0 {
                        base.overheated = true;
                        base.pending_overheat = true;
                    }
                }
                if model_id == "grenade" || model_id == "bugbait" {
                    base.pending_throw = true;
                    play_base_animation(base, metadata, ViewModelActivity::Pullback, false);
                }
                self.last_event = Some(WeaponFireEvent {
                    weapon: base.definition.id.to_owned(),
                    damage: base.definition.damage,
                    pellets: base.definition.pellets,
                    spread_degrees: base.definition.spread_degrees,
                    projectile: base.definition.mode == FireMode::Projectile,
                    melee: base.definition.mode == FireMode::Melee,
                    secondary: false,
                });
                action_finished = false;
            }
        } else if can_attack_secondary && wants_secondary {
            base.next_secondary = base.definition.fire_interval.max(0.18);
            if base.definition.id == "gauss" {
                base.pending_charge = true;
                play_base_animation(base, metadata, ViewModelActivity::Pullback, false);
            } else {
                let activity = match base.definition.id {
                    "grenade" => ViewModelActivity::Roll,
                    _ => ViewModelActivity::Secondary,
                };
                play_base_animation(base, metadata, activity, false);
                self.last_event = Some(WeaponFireEvent {
                    weapon: base.definition.id.to_owned(),
                    damage: base.definition.damage,
                    pellets: base.definition.pellets,
                    spread_degrees: base.definition.spread_degrees,
                    projectile: base.definition.mode == FireMode::Projectile,
                    melee: base.definition.mode == FireMode::Melee,
                    secondary: true,
                });
            }
            action_finished = false;
        }

        if !weapon.lowered
            && base.reload_state == ReloadState::None
            && (base.view_model.looping || action_finished)
            && !wants_primary
            && !wants_secondary
        {
            let wants_idle = movement <= 8.0;
            if wants_idle
                && base.view_model.activity == ViewModelActivity::Idle
                && base.idle_fidget_time <= 0.0
            {
                play_base_animation(base, metadata, ViewModelActivity::Fidget, false);
                base.idle_fidget_time = 9.0 + (base.view_model.animation_variant % 6) as f32;
            } else {
                update_movement_animation(base, metadata, movement_state, movement);
            }
        }

        self.view_model = base.view_model.clone();
    }

    pub fn inspect(&mut self, alternate: bool) {
        let metadata = &self.animation_catalog;
        if let Some(weapon) = self.weapons.get_mut(&self.active) {
            if weapon.base.reload_state != ReloadState::None {
                return;
            }
            let (activity, stop_activity) = if alternate {
                (ViewModelActivity::InspectAlt, ViewModelActivity::InspectAltStop)
            } else {
                (ViewModelActivity::Inspect, ViewModelActivity::InspectStop)
            };
            weapon.base.pending_movement = Some(stop_activity);
            let empty = weapon.base.clip_size_uses_ammo() && weapon.base.clip <= 0;
            play_weapon_animation(weapon, metadata, activity, empty);
            self.view_model = weapon.base.view_model.clone();
        }
    }

    pub fn ammo_text(&self) -> String {
        self.weapons.get(&self.active)
            .map(|weapon| {
                let base = &weapon.base;
                if base.definition.clip_size < 0 {
                    "∞".to_owned()
                } else {
                    format!("{} / {}", base.clip, base.reserve)
                }
            })
            .unwrap_or_default()
    }

    pub fn active_name(&self) -> &str {
        self.weapons.get(&self.active)
            .map(|weapon| weapon.base.definition.display_name)
            .unwrap_or("Hands")
    }
}

impl BaseCombatWeapon {
    fn clip_size_uses_ammo(&self) -> bool {
        self.definition.clip_size > 0
    }
}

fn play_weapon_animation(
    weapon: &mut BaseHLCombatWeapon,
    catalog: &AnimationCatalog,
    activity: ViewModelActivity,
    empty: bool,
) {
    play_base_animation(&mut weapon.base, catalog, activity, empty);
}

fn play_base_animation(
    weapon: &mut BaseCombatWeapon,
    catalog: &AnimationCatalog,
    activity: ViewModelActivity,
    empty: bool,
) {
    let model = weapon.definition.view_model;
    let variant = weapon.view_model.animation_variant;
    let mid_empty = !empty
        && weapon.definition.id == "ar2"
        && weapon.clip > 0
        && weapon.clip <= (weapon.definition.clip_size / 3).max(1);
    let (sequence, duration, looping) = resolve_animation(catalog, model, activity, empty, mid_empty, variant);
    weapon.view_model.play(activity, sequence, duration, looping);
}

fn resolve_animation(
    catalog: &AnimationCatalog,
    model: &str,
    activity: ViewModelActivity,
    empty: bool,
    mid_empty: bool,
    variant: u32,
) -> (String, f32, bool) {
    let candidates = animation_candidates(model, activity, empty, mid_empty);
    let available = catalog.get(model);
    let selected = if let Some(available) = available {
        let matches = candidates.iter()
            .filter(|name| available.contains_key(&name.to_ascii_lowercase()))
            .copied()
            .collect::<Vec<_>>();
        if !matches.is_empty() {
            matches[(variant as usize) % matches.len()]
        } else {
            let fallback_activity = match activity {
                ViewModelActivity::DrawEmpty => Some(ViewModelActivity::Draw),
                ViewModelActivity::FireLast => Some(ViewModelActivity::Fire),
                ViewModelActivity::FireAimed => Some(ViewModelActivity::Fire),
                ViewModelActivity::FireLastAimed => Some(ViewModelActivity::FireLast),
                ViewModelActivity::AimIdle => Some(ViewModelActivity::Idle),
                ViewModelActivity::ReloadEmpty => Some(ViewModelActivity::Reload),
                ViewModelActivity::ReloadStart | ViewModelActivity::ReloadInsert | ViewModelActivity::ReloadFinish => Some(ViewModelActivity::Reload),
                ViewModelActivity::Fidget => Some(ViewModelActivity::Idle),
                ViewModelActivity::InspectAlt => Some(ViewModelActivity::Inspect),
                ViewModelActivity::MeleeKill => Some(ViewModelActivity::MeleeHit),
                ViewModelActivity::MeleeHit => Some(ViewModelActivity::MeleeMiss),
                ViewModelActivity::SprintStart => Some(ViewModelActivity::Sprint),
                ViewModelActivity::SprintEnd => Some(ViewModelActivity::Idle),
                _ => None,
            };
            fallback_activity
                .map(|fallback| animation_candidates(model, fallback, empty, mid_empty))
                .and_then(|fallbacks| fallbacks.iter().find(|name| available.contains_key(&name.to_ascii_lowercase())).copied())
                .or_else(|| animation_candidates(model, ViewModelActivity::Idle, empty, mid_empty).iter()
                    .find(|name| available.contains_key(&name.to_ascii_lowercase())).copied())
                .unwrap_or("idle")
        }
    } else {
        candidates.first().copied().unwrap_or("idle")
    };
    let duration = available
        .and_then(|sequences| sequences.get(&selected.to_ascii_lowercase()).copied())
        .filter(|duration| duration.is_finite() && *duration > 0.02)
        .unwrap_or_else(|| default_animation_duration(activity));
    (selected.to_owned(), duration, is_looping_activity(activity))
}

fn is_looping_activity(activity: ViewModelActivity) -> bool {
    matches!(
        activity,
        ViewModelActivity::Idle
            | ViewModelActivity::Walk
            | ViewModelActivity::Sprint
            | ViewModelActivity::LoweredIdle
            | ViewModelActivity::ChargeIdle
            | ViewModelActivity::AimIdle
    )
}

fn default_animation_duration(activity: ViewModelActivity) -> f32 {
    match activity {
        ViewModelActivity::Draw | ViewModelActivity::DrawEmpty => 0.55,
        ViewModelActivity::Holster => 0.35,
        ViewModelActivity::Fire | ViewModelActivity::FireLast | ViewModelActivity::FireAimed | ViewModelActivity::FireLastAimed | ViewModelActivity::Secondary => 0.2,
        ViewModelActivity::AimIdle => 0.8,
        ViewModelActivity::Reload | ViewModelActivity::ReloadEmpty => 1.15,
        ViewModelActivity::ReloadStart | ViewModelActivity::ReloadFinish => 0.55,
        ViewModelActivity::ReloadInsert => 0.5,
        ViewModelActivity::DryFire => 0.32,
        ViewModelActivity::Walk => 0.65,
        ViewModelActivity::Sprint => 0.55,
        ViewModelActivity::SprintStart | ViewModelActivity::SprintEnd => 0.25,
        ViewModelActivity::LoweredIdle | ViewModelActivity::ChargeIdle => 0.8,
        ViewModelActivity::Lower | ViewModelActivity::Raise => 0.45,
        ViewModelActivity::Fidget | ViewModelActivity::Inspect | ViewModelActivity::InspectAlt => 1.2,
        ViewModelActivity::InspectStop | ViewModelActivity::InspectAltStop => 0.35,
        ViewModelActivity::MeleeMiss | ViewModelActivity::MeleeHit | ViewModelActivity::MeleeKill => 0.45,
        ViewModelActivity::Pump => 0.4,
        ViewModelActivity::Pullback | ViewModelActivity::Throw | ViewModelActivity::Roll | ViewModelActivity::Lob => 0.4,
        ViewModelActivity::Charge | ViewModelActivity::Overheat => 0.7,
        ViewModelActivity::Idle => 0.8,
    }
}

fn animation_candidates(
    model: &str,
    activity: ViewModelActivity,
    empty: bool,
    mid_empty: bool,
) -> &'static [&'static str] {
    use ViewModelActivity as A;
    match activity {
        A::DrawEmpty => match model {
            "pistol" => &["drawempty", "draw_empty", "draw", "draw2"],
            "crossbow" => &["draw_empty", "draw", "draw2"],
            "ar2" => &["IR_draw_EMPTY", "IR_draw", "IR_draw2"],
            _ => &["draw_empty", "drawempty", "draw", "draw2", "IR_draw"],
        },
        A::Draw => &["draw", "IR_draw", "draw2", "IR_draw2", "pickup", "draw3", "draw4", "draw5", "draw6"],
        A::Idle if mid_empty && model == "ar2" => &["idle_midempty", "idle_ironsight_mid", "IR_idle"],
        A::Idle if empty => match model {
            "pistol" => &["idle01empty", "idle01", "idle02", "idle"],
            "crossbow" => &["idle_empty", "idle", "idle2", "idlefidget"],
            "ar2" => &["idle_midempty", "idle_ironsight_mid", "IR_idle", "IR_idle2"],
            _ => &["idle_empty", "idle01empty", "idle_midempty", "idle01", "idle", "idle1"],
        },
        A::Idle => match model {
            "pistol" => &["idle01", "idle02", "idlefidget", "idle_is"],
            "357" => &["idle01", "idle02", "idlefidget", "idle_is"],
            "ar2" => &["IR_idle", "IR_idle2", "IR_idlefidget", "idle_midempty"],
            "rpg" => &["idle1", "idle2", "idlefidget"],
            "crossbow" => &["idle", "idle2", "idlefidget", "idle_is"],
            "physcannon" | "superphyscannon" => &["idle", "hold_idle"],
            "ar3" => &["idle", "idle2", "idlefidget"],
            "gauss" => &["idle01", "idlefidget", "idle01_is"],
            _ => &["idle01", "idle", "IR_idle", "idle1", "idle02", "idle2", "idlefidget"],
        },
        A::AimIdle => match model {
            "pistol" | "357" => &["idle_is"],
            "ar2" if mid_empty => &["idle_ironsight_mid", "idle_midempty"],
            "ar2" => &["idle_ironsight", "IR_idle"],
            "smg1" => &["idle01_is"],
            "shotgun" => &["idle_sighted"],
            "crossbow" => &["idle_is"],
            "gauss" => &["idle01_is"],
            _ => &["idle_is", "idle01_is", "idle_sighted", "idle_ironsight", "IR_idle"],
        },
        A::FireLastAimed => match model {
            "ar2" => &["fire_last_is", "fire_last"],
            "357" => &["fire_is"],
            "pistol" => &["shoot_last", "shoot3_is"],
            _ => &["fire_last_is", "fire_last", "shoot_last"],
        },
        A::FireAimed => match model {
            "pistol" => &["shoot1_is", "shoot2_is", "shoot3_is"],
            "357" => &["fire_is"],
            "ar2" if mid_empty => &["fire_mid_is", "fire1_is", "fire2_is", "fire3_is"],
            "ar2" => &["fire1_is", "fire2_is", "fire3_is"],
            "smg1" => &["fire1_is", "fire2_is", "fire3_is"],
            "shotgun" => &["fire_ironsights"],
            _ => &["fire_is", "fire1_is", "fire2_is", "fire3_is", "fire_ironsights"],
        },
        A::FireLast => match model {
            "pistol" => &["shoot_last", "fire_last", "fire", "fire1"],
            "ar2" => &["fire_last", "fire_last_is", "IR_fire", "fire2"],
            _ => &["fire_last", "shoot_last", "firelast", "fire", "fire01", "fire1"],
        },
        A::Fire if mid_empty && model == "ar2" => &["fire_mid", "fire2", "fire3", "IR_fire"],
        A::Fire => match model {
            "crowbar" | "stunbaton" | "stunstick" => &["misscenter1", "misscenter2", "hitcenter1"],
            "pistol" => &["fire", "fire1", "fire2", "fire3", "shoot1_is"],
            "357" => &["fire", "fire2"],
            "smg1" => &["fire01", "fire02", "fire03", "fire04"],
            "ar2" => &["IR_fire", "fire2", "fire3", "fire4"],
            "ar3" => &["fire1", "fire2", "fire3", "fire4"],
            "gauss" => &["fire1", "fire2", "fire3"],
            "shotgun" => &["fire01", "fire02", "fire03", "fire"],
            "physcannon" | "superphyscannon" => &["fire", "fire2"],
            _ => &["fire", "fire01", "IR_fire", "fire1", "fire2", "fire3"],
        },
        A::Secondary => match model {
            "ar2" => &["IR_fire2", "fire2_is", "IR_fire"],
            "smg1" => &["altfire"],
            "shotgun" => &["altfire", "altfire2"],
            "physcannon" | "superphyscannon" => &["altfire", "altfire2"],
            "gauss" => &["charged_fire", "shake"],
            "bugbait" => &["squeeze", "squeeze2", "squeeze3", "squeeze4", "squeeze5"],
            _ => &["altfire", "IR_fire2", "charged_fire", "squeeze", "altfire2"],
        },
        A::ReloadEmpty => match model {
            "ar3" => &["pickup", "IR_draw"],
            "gauss" => &["draw2", "draw"],
            "pistol" => &["reload_noshot", "reload_noshot2", "reload", "reload2"],
            "shotgun" => &["reload1_empty", "reload1", "reload2", "reload3"],
            "ar2" => &["reloadempty1", "reloadempty2", "IR_reload", "IR_reload2"],
            "crossbow" => &["reload", "reload2", "reload_hot", "reload_hot2"],
            "smg1" => &["reload_empty", "reload_empty2"],
            _ => &["reload_noshot", "reload_empty", "reloadempty1", "reload1_empty", "reload", "reload2"],
        },
        A::Reload if mid_empty && model == "ar2" => &["reload_midempty1", "reload_midempty2", "IR_reload"],
        A::Reload => match model {
            "ar3" => &["pickup", "IR_draw"],
            "gauss" => &["draw2", "draw"],
            "smg1" => &["reload_empty", "reload_empty2"],
            "pistol" => &["reload", "reload2"],
            "357" => &["reload", "reload2", "reload3", "reload4"],
            "ar2" => &["IR_reload", "IR_reload2", "IR_reload3", "IR_reload4"],
            "shotgun" => &["reload1", "reload2", "reload2_1", "reload2_2", "reload2_3", "reload3"],
            "crossbow" => &["reload", "reload2", "reload_hot", "reload_hot2", "reload_zoomed"],
            "rpg" => &["reload", "reload2"],
            _ => &["reload", "IR_reload", "reload2", "reload3", "reload4"],
        },
        A::ReloadStart if model == "shotgun" && empty => &["reload1_empty", "reload1"],
        A::ReloadStart => &["reload1", "reload_start", "reload_empty_start", "reload1_empty"],
        A::ReloadInsert => &["reload2", "reload2_1", "reload2_2", "reload2_3", "reload_insert"],
        A::ReloadFinish => &["reload3", "reload_finish", "reload_from_magin"],
        A::DryFire => &["fireempty", "dryfire", "shoot_dryfire", "fire_empty"],
        A::Holster if empty && model == "pistol" => &["holsterempty", "holster"],
        A::Holster if empty && model == "crossbow" => &["holster_empty", "holster"],
        A::Holster => match model {
            "pistol" => &["holster", "holsterempty"],
            "crossbow" => &["holster", "holster_empty"],
            "ar2" => &["IR_holster", "holster"],
            _ => &["holster", "IR_holster", "holsterempty", "holster_empty"],
        },
        A::Walk if mid_empty && model == "ar2" => &["Walk_midempty", "Walk"],
        A::Walk => &["Walk", "walk"],
        A::Sprint if mid_empty && model == "ar2" => &["SprintMID", "Sprint"],
        A::Sprint => &["Sprint", "sprint"],
        A::SprintStart => &["idletosprint", "idletosprint2", "Sprint", "sprint"],
        A::SprintEnd => &["sprinttoidle", "sprinttoidle2", "idle01", "idle"],
        A::LoweredIdle => &["lowidle", "lowered", "down_idle"],
        A::Lower => &["lowtoidle", "lowtoidle2", "idle_to_lowered", "up_to_down"],
        A::Raise => &["idletolow", "lowered_to_idle", "down_to_up"],
        A::Fidget => &["idlefidget", "idlefidgetrare", "fidget", "shake"],
        A::Inspect => match model {
            "rpg" => &["inspect2"],
            _ => &["inspect1", "inspect"],
        },
        A::InspectAlt => match model {
            "rpg" => &["inspect1"],
            _ => &["inspect2"],
        },
        A::InspectStop => &["inspectstop", "idle"],
        A::InspectAltStop => &["inspect2stop", "inspectstop", "idle"],
        A::MeleeMiss => &["misscenter1", "misscenter2", "fire", "fire01"],
        A::MeleeHit => &["hitcenter1", "hitcenter2", "hitcenter3", "misscenter1"],
        A::MeleeKill => &["hitkill1", "hitcenter3", "hitcenter2"],
        A::Pump => &["pump", "pump2", "pump3", "pump4"],
        A::Pullback => &["drawbackhigh", "drawbacklow", "drawback", "shake"],
        A::Throw => &["throw"],
        A::Roll => &["roll", "lob", "throw"],
        A::Lob => &["lob", "throw"],
        A::Charge if model == "gauss" => &["charged_fire"],
        A::Charge => &["charged_fire", "shake", "altfire"],
        A::ChargeIdle => &["hold_idle", "idle", "idle01"],
        A::Overheat => &["overheat", "overheat2", "overheat3", "overheat4", "shake"],
    }
}

fn start_reload(base: &mut BaseCombatWeapon, catalog: &AnimationCatalog) -> bool {
    if base.definition.reload_style == ReloadStyle::None
        || base.reload_state != ReloadState::None
        || base.definition.clip_size <= 0
        || base.clip >= base.definition.clip_size
        || base.reserve <= 0
    {
        return false;
    }

    base.pending_pump = false;
    base.pending_throw = false;
    base.pending_charge = false;
    base.pending_overheat = false;
    match base.definition.reload_style {
        ReloadStyle::None => false,
        ReloadStyle::Magazine => {
            base.reload_state = ReloadState::Magazine;
            let empty = base.clip == 0;
            let activity = if base.definition.id == "grenade" {
                ViewModelActivity::Draw
            } else if empty {
                ViewModelActivity::ReloadEmpty
            } else {
                ViewModelActivity::Reload
            };
            play_base_animation(base, catalog, activity, empty);
            base.reload_remaining = base.view_model.sequence_duration;
            true
        }
        ReloadStyle::SingleShell => {
            base.reload_state = ReloadState::ShotgunStart;
            let empty = base.clip == 0;
            play_base_animation(base, catalog, ViewModelActivity::ReloadStart, empty);
            base.reload_remaining = base.view_model.sequence_duration;
            true
        }
    }
}

fn update_movement_animation(
    base: &mut BaseCombatWeapon,
    catalog: &AnimationCatalog,
    movement_state: WeaponMovement,
    movement_speed: f32,
) {
    let desired = if movement_state.sprint && movement_speed > 35.0 {
        ViewModelActivity::Sprint
    } else if (movement_state.walk || movement_state.duck) && movement_speed > 8.0 {
        ViewModelActivity::Walk
    } else if base.aiming {
        ViewModelActivity::AimIdle
    } else {
        ViewModelActivity::Idle
    };
    let current = base.view_model.activity;
    if base.view_model.activity == ViewModelActivity::LoweredIdle && desired == ViewModelActivity::Idle {
        return;
    }
    if current == desired && base.view_model.looping {
        return;
    }

    if desired == ViewModelActivity::Sprint
        && current != ViewModelActivity::Sprint
        && current != ViewModelActivity::SprintStart
    {
        play_base_animation(base, catalog, ViewModelActivity::SprintStart, false);
        if base.view_model.sequence.to_ascii_lowercase().starts_with("idletosprint") {
            base.pending_movement = Some(ViewModelActivity::Sprint);
        } else {
            play_base_animation(base, catalog, ViewModelActivity::Sprint, true);
        }
        return;
    }

    if current == ViewModelActivity::Sprint
        && desired != ViewModelActivity::Sprint
    {
        play_base_animation(base, catalog, ViewModelActivity::SprintEnd, false);
        if base.view_model.sequence.to_ascii_lowercase().starts_with("sprinttoidle") {
            base.pending_movement = Some(desired);
        } else {
            play_base_animation(base, catalog, desired, true);
        }
        return;
    }

    play_base_animation(base, catalog, desired, desired == ViewModelActivity::Idle
        || desired == ViewModelActivity::Walk
        || desired == ViewModelActivity::Sprint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_weapon_uses_holster_before_draw() {
        let mut weapons = WeaponSystem::default();
        assert_eq!(weapons.active, "crowbar");
        assert!(weapons.deploy("smg1"));
        assert_eq!(weapons.active, "crowbar");
        assert_eq!(weapons.view_model.activity, ViewModelActivity::Holster);
        for _ in 0..9 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        assert_eq!(weapons.active, "smg1");
        assert_eq!(weapons.view_model.activity, ViewModelActivity::Draw);
    }

    #[test]
    fn selecting_current_weapon_cancels_pending_switch() {
        let mut weapons = WeaponSystem::default();
        assert!(weapons.deploy("smg1"));
        assert_eq!(weapons.view_model.activity, ViewModelActivity::Holster);
        assert!(weapons.deploy("crowbar"));
        assert_eq!(weapons.active, "crowbar");
        assert_eq!(weapons.view_model.activity, ViewModelActivity::Draw);
        for _ in 0..30 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        assert_eq!(weapons.active, "crowbar");
    }

    #[test]
    fn lower_and_raise_use_the_correct_mdl_transitions() {
        let mut weapons = WeaponSystem::default();
        let mut sequences = HashMap::new();
        sequences.insert("idle01".to_owned(), 0.8);
        sequences.insert("lowtoidle".to_owned(), 0.3);
        sequences.insert("idletolow".to_owned(), 0.3);
        sequences.insert("lowidle".to_owned(), 0.5);
        let mut catalog = HashMap::new();
        catalog.insert("crowbar".to_owned(), sequences);
        weapons.set_animation_catalog(catalog);
        for _ in 0..30 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }

        weapons.update_with_input(
            0.016, false, false, false, false, false, false, false, false, true,
            0.0, [0.0; 2], WeaponMovement::default(),
        );
        assert_eq!(weapons.view_model.sequence, "lowtoidle");
        for _ in 0..20 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        assert_eq!(weapons.view_model.sequence, "lowidle");

        weapons.update_with_input(
            0.016, false, false, false, false, false, false, false, false, true,
            0.0, [0.0; 2], WeaponMovement::default(),
        );
        assert_eq!(weapons.view_model.sequence, "idletolow");
    }

    #[test]
    fn ironsight_mode_uses_model_specific_sequences() {
        let mut weapons = WeaponSystem::default();
        let mut pistol_sequences = HashMap::new();
        for (name, duration) in [
            ("draw", 0.3),
            ("idle01", 0.8),
            ("idle_is", 0.8),
            ("shoot1_is", 0.22),
            ("shoot2_is", 0.22),
            ("shoot3_is", 0.22),
        ] {
            pistol_sequences.insert(name.to_owned(), duration);
        }
        let mut catalog = HashMap::new();
        catalog.insert("pistol".to_owned(), pistol_sequences);
        weapons.set_animation_catalog(catalog);
        assert!(weapons.deploy("pistol"));
        for _ in 0..30 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        weapons.update_with_input(
            0.016, false, false, false, false, false, false, false, true, false,
            0.0, [0.0; 2], WeaponMovement::default(),
        );
        assert_eq!(weapons.view_model.sequence, "idle_is");
        weapons.update(0.016, true, false, false, 0.0, [0.0; 2]);
        assert!(matches!(weapons.view_model.sequence.as_str(), "shoot1_is" | "shoot2_is" | "shoot3_is"));
    }

    #[test]
    fn inspect_plays_return_transition_before_idle() {
        let mut weapons = WeaponSystem::default();
        let mut sequences = HashMap::new();
        for (name, duration) in [
            ("idle01", 0.8),
            ("draw", 0.3),
            ("inspect1", 0.4),
            ("inspectstop", 0.2),
            ("inspect2", 0.4),
            ("inspect2stop", 0.2),
        ] {
            sequences.insert(name.to_owned(), duration);
        }
        let mut catalog = HashMap::new();
        catalog.insert("crowbar".to_owned(), sequences);
        weapons.set_animation_catalog(catalog);
        for _ in 0..30 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        weapons.inspect(false);
        assert_eq!(weapons.view_model.sequence, "inspect1");
        for _ in 0..30 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        assert_eq!(weapons.view_model.sequence, "idle01");
    }

    #[test]
    fn automatic_weapon_respects_fire_interval_and_ammo() {
        let mut weapons = WeaponSystem::default();
        weapons.deploy("smg1");
        for _ in 0..20 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        let initial = weapons.weapons["smg1"].base.clip;
        weapons.update(0.016, false, true, false, 0.0, [0.0; 2]);
        assert_eq!(weapons.weapons["smg1"].base.clip, initial - 1);
        assert!(weapons.last_event.is_some());
        weapons.update(0.016, false, true, false, 0.0, [0.0; 2]);
        assert_eq!(weapons.weapons["smg1"].base.clip, initial - 1);
    }

    #[test]
    fn automatic_weapon_repeats_before_fire_animation_finishes() {
        let mut weapons = WeaponSystem::default();
        weapons.deploy("smg1");
        for _ in 0..20 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        let initial = weapons.weapons["smg1"].base.clip;
        weapons.update(0.05, false, true, false, 0.0, [0.0; 2]);
        weapons.update(0.05, false, true, false, 0.0, [0.0; 2]);
        weapons.update(0.05, false, true, false, 0.0, [0.0; 2]);
        assert_eq!(weapons.weapons["smg1"].base.clip, initial - 2);
    }

    #[test]
    fn mdl_animation_catalog_selects_real_sequence_and_duration() {
        let mut weapons = WeaponSystem::default();
        weapons.weapons.get_mut("crowbar").unwrap().base.view_model.activity = ViewModelActivity::MeleeMiss;
        let mut sequences = HashMap::new();
        sequences.insert("misscenter1".to_owned(), 0.42);
        sequences.insert("misscenter2".to_owned(), 0.51);
        let mut catalog = HashMap::new();
        catalog.insert("crowbar".to_owned(), sequences);
        weapons.set_animation_catalog(catalog);
        let weapon = &weapons.weapons["crowbar"].base.view_model;
        assert!(weapon.sequence == "misscenter1" || weapon.sequence == "misscenter2");
        assert!(weapon.sequence_duration > 0.4 && weapon.sequence_duration < 0.52);
    }

    #[test]
    fn magazine_reload_transfers_reserve_ammo() {
        let mut weapons = WeaponSystem::default();
        weapons.deploy("pistol");
        for _ in 0..20 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        weapons.weapons.get_mut("pistol").unwrap().base.clip = 3;
        weapons.update(0.016, false, false, true, 0.0, [0.0; 2]);
        for _ in 0..100 { weapons.update(0.016, false, false, false, 0.0, [0.0; 2]); }
        assert_eq!(weapons.weapons["pistol"].base.clip, 18);
        assert_eq!(weapons.weapons["pistol"].base.reserve, 135);
    }

    #[test]
    fn grenade_replenishes_with_draw_animation() {
        let mut weapons = WeaponSystem::default();
        assert!(weapons.deploy("grenade"));
        for _ in 0..30 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        let grenade = &mut weapons.weapons.get_mut("grenade").unwrap().base;
        grenade.clip = 0;
        grenade.reserve = 2;
        weapons.update(0.016, false, false, true, 0.0, [0.0; 2]);
        assert_eq!(weapons.view_model.activity, ViewModelActivity::Draw);
        for _ in 0..80 {
            weapons.update(0.016, false, false, false, 0.0, [0.0; 2]);
        }
        assert_eq!(weapons.weapons["grenade"].base.clip, 1);
        assert_eq!(weapons.weapons["grenade"].base.reserve, 1);
    }

    #[test]
    fn shotgun_reloads_one_shell_per_insert_cycle() {
        let mut weapons = WeaponSystem::default();
        weapons.deploy("shotgun");
        weapons.weapons.get_mut("shotgun").unwrap().base.clip = 2;
        for _ in 0..20 {
            weapons.update(0.05, false, false, false, 0.0, [0.0; 2]);
        }
        weapons.update(0.016, false, false, true, 0.0, [0.0; 2]);
        for _ in 0..200 { weapons.update(0.016, false, false, false, 0.0, [0.0; 2]); }
        assert_eq!(weapons.weapons["shotgun"].base.clip, 6);
        assert_eq!(weapons.weapons["shotgun"].base.reserve, 26);
    }
}
