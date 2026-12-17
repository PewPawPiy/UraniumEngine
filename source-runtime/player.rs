use crate::bsp::{BspCollisionBrush, BspMap};

const PLAYER_HALF_WIDTH: f32 = 16.0;
const PLAYER_HEIGHT: f32 = 72.0;
const PLAYER_DUCK_HEIGHT: f32 = 36.0;
const GRAVITY: f32 = 800.0;
const JUMP_SPEED: f32 = 268.0;
const STEP_HEIGHT: f32 = 18.0;
const TRACE_EPSILON: f32 = 0.03125;

#[derive(Clone, Copy, Default)]
pub struct PlayerInput {
    pub forward: f32,
    pub side: f32,
    pub jump_pressed: bool,
    pub duck: bool,
    pub sprint: bool,
    pub walk: bool,
}

#[derive(Clone, Debug)]
pub struct Player {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub ducked: bool,
}

#[derive(Clone, Copy)]
struct TraceResult {
    fraction: f32,
    normal: [f32; 3],
    hit: bool,
}

#[derive(Clone, Copy)]
struct MoveResult {
    position: [f32; 3],
    velocity: [f32; 3],
    hit_wall: bool,
}

impl Player {
    pub fn spawn(map: &BspMap) -> Result<Self, String> {
        let (position, pitch, yaw) = map.player_start().ok_or_else(|| {
            "На карте не найдена точка info_player_start, info_player_deathmatch или info_player_coop с origin.".to_owned()
        })?;
        Ok(Self {
            position,
            velocity: [0.0; 3],
            yaw: yaw.to_radians(),
            pitch: pitch.to_radians(),
            on_ground: false,
            ducked: false,
        })
    }

    pub fn eye_position(&self) -> [f32; 3] {
        let eye_height = if self.ducked { 28.0 } else { 64.0 };
        [self.position[0], self.position[1], self.position[2] + eye_height]
    }

    pub fn update(
        &mut self,
        map: &BspMap,
        input: PlayerInput,
        mouse_delta: [f32; 2],
        frame_time: f32,
    ) {
        let dt = frame_time.clamp(0.0, 0.05);
        if dt <= 0.0 {
            return;
        }

        self.yaw = (self.yaw - mouse_delta[0] * 0.0022).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch - mouse_delta[1] * 0.0022).clamp(-1.5533, 1.5533);

        if input.duck {
            self.ducked = true;
        } else if self.ducked {
            let test_position = [self.position[0], self.position[1], self.position[2] + 0.1];
            let trace = trace_hull(&map.collision_brushes, test_position, test_position, false);
            if !trace.hit {
                self.ducked = false;
            }
        }

        let was_grounded = self.on_ground;
        if was_grounded && self.velocity[2] < 0.0 {
            self.velocity[2] = 0.0;
        }

        if was_grounded {
            let speed = length2(self.velocity[0], self.velocity[1]);
            if speed > 0.0 {
                let control = speed.max(100.0);
                let drop = control * 6.0 * dt;
                let new_speed = (speed - drop).max(0.0);
                if new_speed != speed {
                    let scale = new_speed / speed;
                    self.velocity[0] *= scale;
                    self.velocity[1] *= scale;
                }
            }
        }

        let forward = [self.yaw.cos(), self.yaw.sin()];
        let right = [self.yaw.sin(), -self.yaw.cos()];
        let mut wish = [
            forward[0] * input.forward + right[0] * input.side,
            forward[1] * input.forward + right[1] * input.side,
        ];
        let wish_length = length2(wish[0], wish[1]);
        if wish_length > 1.0 {
            wish[0] /= wish_length;
            wish[1] /= wish_length;
        }

        let max_speed = if self.ducked {
            90.0
        } else if input.walk {
            80.0
        } else if input.sprint {
            320.0
        } else {
            190.0
        };
        let wish_speed = max_speed * wish_length.min(1.0);
        let current_speed = self.velocity[0] * wish[0] + self.velocity[1] * wish[1];
        let add_speed = wish_speed - current_speed;
        if add_speed > 0.0 {
            let acceleration = if was_grounded { 10.0 } else { 2.0 };
            let amount = (acceleration * dt * wish_speed).min(add_speed);
            self.velocity[0] += wish[0] * amount;
            self.velocity[1] += wish[1] * amount;
        }

        if input.jump_pressed && self.on_ground && !self.ducked {
            self.velocity[2] = JUMP_SPEED;
            self.on_ground = false;
        }

        if !self.on_ground {
            self.velocity[2] -= GRAVITY * dt;
        }

        let start = self.position;
        let initial_velocity = self.velocity;
        let normal_move = slide_move(&map.collision_brushes, start, initial_velocity, dt, self.ducked);
        let mut chosen = normal_move;

        if was_grounded && normal_move.hit_wall && initial_velocity[2] <= 0.0 {
            let raised_end = [start[0], start[1], start[2] + STEP_HEIGHT];
            let up_trace = trace_hull(&map.collision_brushes, start, raised_end, self.ducked);
            if !up_trace.hit {
                let raised_start = raised_end;
                let raised_move = slide_move(&map.collision_brushes, raised_start, initial_velocity, dt, self.ducked);
                let down_end = [raised_move.position[0], raised_move.position[1], raised_move.position[2] - STEP_HEIGHT - 2.0];
                let down_trace = trace_hull(&map.collision_brushes, raised_move.position, down_end, self.ducked);
                if down_trace.hit && down_trace.normal[2] > 0.7 {
                    let stepped_position = add_scaled(raised_move.position, sub(down_end, raised_move.position), down_trace.fraction);
                    let normal_distance = horizontal_distance_squared(start, normal_move.position);
                    let stepped_distance = horizontal_distance_squared(start, stepped_position);
                    if stepped_distance > normal_distance + 0.01 {
                        chosen = MoveResult {
                            position: stepped_position,
                            velocity: [raised_move.velocity[0], raised_move.velocity[1], 0.0],
                            hit_wall: false,
                        };
                    }
                }
            }
        }

        self.position = chosen.position;
        self.velocity = chosen.velocity;
        self.on_ground = false;

        let ground_end = [self.position[0], self.position[1], self.position[2] - 2.5];
        let ground_trace = trace_hull(&map.collision_brushes, self.position, ground_end, self.ducked);
        if ground_trace.hit && ground_trace.normal[2] > 0.7 && self.velocity[2] <= 0.0 {
            self.position = add_scaled(self.position, sub(ground_end, self.position), ground_trace.fraction);
            self.velocity[2] = 0.0;
            self.on_ground = true;
        }
    }
}

fn slide_move(
    brushes: &[BspCollisionBrush],
    start: [f32; 3],
    mut velocity: [f32; 3],
    dt: f32,
    ducked: bool,
) -> MoveResult {
    let mut position = start;
    let mut time_left = dt;
    let mut planes = Vec::<[f32; 3]>::with_capacity(5);
    let mut hit_wall = false;

    for _ in 0..5 {
        if length3(velocity) < 0.001 || time_left <= 0.0001 {
            break;
        }
        let end = add_scaled(position, velocity, time_left);
        let trace = trace_hull(brushes, position, end, ducked);
        if !trace.hit {
            position = end;
            break;
        }

        if trace.normal[2] < 0.7 {
            hit_wall = true;
        }
        if trace.fraction > 0.0 {
            position = add_scaled(position, sub(end, position), trace.fraction);
        }
        time_left *= 1.0 - trace.fraction;
        if !planes.iter().any(|plane| dot(*plane, trace.normal) > 0.999) {
            planes.push(trace.normal);
        }

        let original = velocity;
        let mut clipped = original;
        for plane in &planes {
            let into = dot(clipped, *plane);
            if into < 0.0 {
                clipped = sub(clipped, scale(*plane, into));
            }
        }
        if planes.len() >= 2 && length3(clipped) < 0.001 {
            let crease = cross(planes[0], planes[1]);
            let crease_length = length3(crease);
            if crease_length > 0.001 {
                let direction = scale(crease, 1.0 / crease_length);
                clipped = scale(direction, dot(original, direction));
            }
        }
        if dot(clipped, original) <= 0.0 {
            velocity = [0.0; 3];
            break;
        }
        velocity = clipped;
    }

    MoveResult {
        position,
        velocity,
        hit_wall,
    }
}

fn trace_hull(
    brushes: &[BspCollisionBrush],
    start: [f32; 3],
    end: [f32; 3],
    ducked: bool,
) -> TraceResult {
    let mins = [-PLAYER_HALF_WIDTH, -PLAYER_HALF_WIDTH, 0.0];
    let maxs = [PLAYER_HALF_WIDTH, PLAYER_HALF_WIDTH, if ducked { PLAYER_DUCK_HEIGHT } else { PLAYER_HEIGHT }];
    let mut best = TraceResult {
        fraction: 1.0,
        normal: [0.0, 0.0, 0.0],
        hit: false,
    };

    for brush in brushes {
        let mut enter_fraction = -1.0f32;
        let mut leave_fraction = 1.0f32;
        let mut enter_normal = [0.0; 3];
        let mut starts_out = false;
        let mut ends_out = false;
        let mut rejected = false;

        for plane in &brush.planes {
            let minimum_support = plane.normal[0] * if plane.normal[0] >= 0.0 { mins[0] } else { maxs[0] }
                + plane.normal[1] * if plane.normal[1] >= 0.0 { mins[1] } else { maxs[1] }
                + plane.normal[2] * if plane.normal[2] >= 0.0 { mins[2] } else { maxs[2] };
            let expanded_distance = plane.distance - minimum_support;
            let distance_start = dot(start, plane.normal) - expanded_distance;
            let distance_end = dot(end, plane.normal) - expanded_distance;

            if distance_start > 0.0 {
                starts_out = true;
            }
            if distance_end > 0.0 {
                ends_out = true;
            }

            if distance_start > 0.0 && distance_end > 0.0 {
                rejected = true;
                break;
            }

            if distance_start <= 0.0 && distance_end <= 0.0 {
                if distance_start >= -0.0001 && distance_end < -0.0001 {
                    let denominator = distance_start - distance_end;
                    let fraction = if denominator.abs() > f32::EPSILON { distance_start / denominator } else { 0.0 };
                    if fraction > enter_fraction {
                        enter_fraction = fraction.max(0.0);
                        enter_normal = plane.normal;
                    }
                }
                continue;
            }

            if distance_start > distance_end {
                let fraction = ((distance_start - TRACE_EPSILON) / (distance_start - distance_end)).max(0.0);
                if fraction > enter_fraction {
                    enter_fraction = fraction;
                    enter_normal = plane.normal;
                }
            } else {
                let fraction = (distance_start + TRACE_EPSILON) / (distance_start - distance_end);
                leave_fraction = leave_fraction.min(fraction);
            }
        }

        if rejected {
            continue;
        }
        if !starts_out && !ends_out {
            if start == end && best.fraction > 0.0 {
                best = TraceResult {
                    fraction: 0.0,
                    normal: [0.0, 0.0, 0.0],
                    hit: true,
                };
            }
            continue;
        }
        if enter_fraction >= leave_fraction || !starts_out {
            continue;
        }
        if enter_fraction >= 0.0 && enter_fraction < best.fraction && enter_fraction <= 1.0 {
            best = TraceResult {
                fraction: enter_fraction.clamp(0.0, 1.0),
                normal: enter_normal,
                hit: true,
            };
        }
    }

    best
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], value: f32) -> [f32; 3] {
    [a[0] * value, a[1] * value, a[2] * value]
}

fn add_scaled(a: [f32; 3], b: [f32; 3], value: f32) -> [f32; 3] {
    [a[0] + b[0] * value, a[1] + b[1] * value, a[2] + b[2] * value]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length2(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn length3(value: [f32; 3]) -> f32 {
    dot(value, value).sqrt()
}

fn horizontal_distance_squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    let x = a[0] - b[0];
    let y = a[1] - b[1];
    x * x + y * y
}
