use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_PARTICLES: usize = 2_000;
const GRID_SIZE: f32 = 0.16;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct ParticleInput {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub vx: f32,
    #[serde(default)]
    pub vy: f32,
    #[serde(default = "default_weight")]
    pub weight: f32,
}

fn default_weight() -> f32 { 1.0 }

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
pub struct ParticleOutput {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct MotionConfig {
    pub bullish: f32,
    pub bearish: f32,
    pub iterations: u16,
    pub repulsion: f32,
    pub damping: f32,
}

impl Default for MotionConfig {
    fn default() -> Self {
        Self { bullish: 0.0, bearish: 0.0, iterations: 48, repulsion: 0.012, damping: 0.88 }
    }
}

#[derive(Debug, PartialEq)]
pub enum MotionError {
    TooManyParticles,
    NonFiniteInput,
    InvalidConfig,
    DuplicateParticleId,
}

fn cell(value: f32) -> i32 { (value / GRID_SIZE).floor() as i32 }

/// Deterministic 2D force integration for the desktop vector-space renderer.
///
/// A uniform spatial hash limits repulsion checks to nearby cells instead of
/// comparing every particle with every other particle. Complexity is O(n*k)
/// for locally bounded density rather than an unconditional O(n²) pass.
pub fn simulate(
    particles: &[ParticleInput],
    config: MotionConfig,
) -> Result<Vec<ParticleOutput>, MotionError> {
    if particles.len() > MAX_PARTICLES { return Err(MotionError::TooManyParticles); }
    let mut ids = HashSet::with_capacity(particles.len());
    if particles.iter().any(|particle| !ids.insert(particle.id)) {
        return Err(MotionError::DuplicateParticleId);
    }
    if particles.iter().any(|p| ![p.x,p.y,p.vx,p.vy,p.weight].iter().all(|v| v.is_finite())) {
        return Err(MotionError::NonFiniteInput);
    }
    if ![config.bullish,config.bearish,config.repulsion,config.damping].iter().all(|v| v.is_finite())
        || config.repulsion < 0.0 || !(0.0..=1.0).contains(&config.damping) {
        return Err(MotionError::InvalidConfig);
    }

    let mut positions: Vec<[f32; 2]> = particles.iter().map(|p| [p.x.clamp(-2.0,2.0), p.y.clamp(-2.0,2.0)]).collect();
    let mut velocities: Vec<[f32; 2]> = particles.iter().map(|p| [p.vx,p.vy]).collect();
    let iterations = config.iterations.clamp(1, 240);
    let bullish = config.bullish.clamp(-1.0, 1.0);
    let bearish = config.bearish.clamp(-1.0, 1.0);
    // Bound force magnitude even when a caller supplies an extreme finite value.
    let repulsion = config.repulsion.clamp(0.0, 0.25);

    for _ in 0..iterations {
        let mut grid: HashMap<(i32,i32), Vec<usize>> = HashMap::with_capacity(particles.len());
        for (index, p) in positions.iter().enumerate() {
            grid.entry((cell(p[0]),cell(p[1]))).or_default().push(index);
        }
        let mut next = positions.clone();
        for i in 0..positions.len() {
            let p = positions[i];
            let gx = cell(p[0]); let gy = cell(p[1]);
            let mut fx = bullish * 0.0015 - p[0] * 0.0008;
            let mut fy = bearish * 0.0015 - p[1] * 0.0008;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(neighbors) = grid.get(&(gx+dx,gy+dy)) {
                        for &j in neighbors {
                            if i == j { continue; }
                            let ox = p[0] - positions[j][0];
                            let oy = p[1] - positions[j][1];
                            let distance_sq = ox*ox + oy*oy;
                            if distance_sq < GRID_SIZE*GRID_SIZE {
                                if distance_sq <= 1.0e-7 {
                                    // Coincident particles need a stable separating direction.
                                    // Derive it from the unordered ID pair so the force is
                                    // deterministic and equal/opposite for the two particles.
                                    let low = particles[i].id.min(particles[j].id);
                                    let high = particles[i].id.max(particles[j].id);
                                    let hash = low.wrapping_mul(0x9E37_79B9)
                                        ^ high.wrapping_mul(0x85EB_CA6B);
                                    let directions = [
                                        [1.0_f32, 0.0_f32],
                                        [0.70710677, 0.70710677],
                                        [0.0, 1.0],
                                        [-0.70710677, 0.70710677],
                                        [-1.0, 0.0],
                                        [-0.70710677, -0.70710677],
                                        [0.0, -1.0],
                                        [0.70710677, -0.70710677],
                                    ];
                                    let direction = directions[(hash as usize) & 7];
                                    let sign = if particles[i].id < particles[j].id { 1.0 } else { -1.0 };
                                    let strength = repulsion * 18.0;
                                    fx += direction[0] * sign * strength;
                                    fy += direction[1] * sign * strength;
                                } else {
                                    let inverse = distance_sq.sqrt().recip();
                                    let strength = repulsion * inverse.min(18.0);
                                    fx += ox * inverse * strength;
                                    fy += oy * inverse * strength;
                                }
                            }
                        }
                    }
                }
            }
            let weight = particles[i].weight.clamp(0.1, 4.0);
            velocities[i][0] = (velocities[i][0] + fx * weight).clamp(-0.035,0.035) * config.damping;
            velocities[i][1] = (velocities[i][1] + fy * weight).clamp(-0.035,0.035) * config.damping;
            next[i][0] = (p[0] + velocities[i][0]).clamp(-1.5,1.5);
            next[i][1] = (p[1] + velocities[i][1]).clamp(-1.5,1.5);
        }
        positions = next;
    }

    Ok(particles.iter().enumerate().map(|(i,p)| ParticleOutput {
        id: p.id, x: positions[i][0], y: positions[i][1], vx: velocities[i][0], vy: velocities[i][1]
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_bounded() {
        let particles = vec![
            ParticleInput { id: 1, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 },
            ParticleInput { id: 2, x: 0.01, y: 0.01, vx: 0.0, vy: 0.0, weight: 1.0 },
        ];
        let config = MotionConfig { bullish: 0.7, bearish: 0.2, ..Default::default() };
        let first = simulate(&particles, config).unwrap();
        let second = simulate(&particles, config).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].x, second[0].x);
        assert!(first.iter().all(|p| p.x.abs() <= 1.5 && p.y.abs() <= 1.5));
        assert_ne!(first[0].x, first[1].x);
    }

    #[test]
    fn rejects_non_finite_inputs() {
        let particles = [ParticleInput { id: 1, x: f32::NAN, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 }];
        assert_eq!(simulate(&particles, MotionConfig::default()), Err(MotionError::NonFiniteInput));
    }

    #[test]
    fn separates_coincident_particles_deterministically() {
        let particles = [
            ParticleInput { id: 11, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 },
            ParticleInput { id: 22, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 },
        ];
        let config = MotionConfig { bullish: 0.0, bearish: 0.0, iterations: 8, ..Default::default() };
        let first = simulate(&particles, config).unwrap();
        let second = simulate(&particles, config).unwrap();

        assert_eq!(first, second);
        assert_ne!((first[0].x, first[0].y), (first[1].x, first[1].y));
        let dx = first[0].x - particles[0].x;
        let dy = first[0].y - particles[0].y;
        let other_dx = first[1].x - particles[1].x;
        let other_dy = first[1].y - particles[1].y;
        assert!((dx + other_dx).abs() < 1.0e-6);
        assert!((dy + other_dy).abs() < 1.0e-6);
    }

    #[test]
    fn rejects_duplicate_particle_ids() {
        let particles = [
            ParticleInput { id: 7, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 },
            ParticleInput { id: 7, x: 0.2, y: 0.2, vx: 0.0, vy: 0.0, weight: 1.0 },
        ];
        assert_eq!(
            simulate(&particles, MotionConfig::default()),
            Err(MotionError::DuplicateParticleId)
        );
    }

    #[test]
    fn extreme_finite_repulsion_keeps_output_finite_and_bounded() {
        let particles = [
            ParticleInput { id: 1, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 },
            ParticleInput { id: 2, x: 0.001, y: 0.001, vx: 0.0, vy: 0.0, weight: 1.0 },
        ];
        let config = MotionConfig { repulsion: f32::MAX, ..Default::default() };
        let output = simulate(&particles, config).unwrap();
        assert!(output.iter().all(|p| {
            p.x.is_finite() && p.y.is_finite() && p.vx.is_finite() && p.vy.is_finite()
                && p.x.abs() <= 1.5 && p.y.abs() <= 1.5
        }));
    }

    #[test]
    fn enforces_particle_limit() {
        let particles = vec![ParticleInput { id: 0, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, weight: 1.0 }; MAX_PARTICLES+1];
        assert_eq!(simulate(&particles, MotionConfig::default()), Err(MotionError::TooManyParticles));
    }
}

//! Deterministic bounded 3D force integration for Qoin's mechanics engine.
//! This is a visualization/research projection only; it never creates trading signals.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_3D_PARTICLES: usize = 512;
const CELL: f32 = 0.20;
const BOUNDS: f32 = 2.0;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct Particle3DInput {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)] pub vx: f32,
    #[serde(default)] pub vy: f32,
    #[serde(default)] pub vz: f32,
    #[serde(default = "one")] pub weight: f32,
}
fn one() -> f32 { 1.0 }

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
pub struct Particle3DOutput {
    pub id: u32,
    pub x: f32, pub y: f32, pub z: f32,
    pub vx: f32, pub vy: f32, pub vz: f32,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct Motion3DConfig {
    pub bullish: f32,
    pub bearish: f32,
    pub structural: f32,
    pub iterations: u16,
    pub repulsion: f32,
    pub damping: f32,
}
impl Default for Motion3DConfig {
    fn default() -> Self {
        Self { bullish: 0.0, bearish: 0.0, structural: 0.0, iterations: 48, repulsion: 0.012, damping: 0.88 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion3DError {
    TooManyParticles,
    NonFiniteInput,
    InvalidConfig,
    DuplicateParticleId,
}
fn cell3(v: f32) -> i32 { (v / CELL).floor() as i32 }

/// Spatially hashed 3D force integration. Only particles in the 27 adjacent
/// cells are tested for repulsion; the integration order is deterministic.
pub fn simulate_3d(
    particles: &[Particle3DInput],
    config: Motion3DConfig,
) -> Result<Vec<Particle3DOutput>, Motion3DError> {
    if particles.len() > MAX_3D_PARTICLES { return Err(Motion3DError::TooManyParticles); }
    let mut ids = HashSet::with_capacity(particles.len());
    if particles.iter().any(|p| !ids.insert(p.id)) { return Err(Motion3DError::DuplicateParticleId); }
    if particles.iter().any(|p| ![p.x,p.y,p.z,p.vx,p.vy,p.vz,p.weight].iter().all(|v|v.is_finite()) || p.weight <= 0.0) {
        return Err(Motion3DError::NonFiniteInput);
    }
    if ![config.bullish,config.bearish,config.structural,config.repulsion,config.damping].iter().all(|v|v.is_finite())
        || config.repulsion < 0.0 || !(0.0..=1.0).contains(&config.damping) {
        return Err(Motion3DError::InvalidConfig);
    }
    let mut pos: Vec<[f32;3]> = particles.iter().map(|p|[p.x.clamp(-BOUNDS,BOUNDS),p.y.clamp(-BOUNDS,BOUNDS),p.z.clamp(-BOUNDS,BOUNDS)]).collect();
    let mut vel: Vec<[f32;3]> = particles.iter().map(|p|[p.vx.clamp(-4.0,4.0),p.vy.clamp(-4.0,4.0),p.vz.clamp(-4.0,4.0)]).collect();
    let iterations=config.iterations.clamp(1,120);
    let drive=[config.bullish.clamp(-1.0,1.0),config.bearish.clamp(-1.0,1.0),config.structural.clamp(-1.0,1.0)];
    let repulsion=config.repulsion.clamp(0.0,0.25);
    for _ in 0..iterations {
        let mut grid:HashMap<(i32,i32,i32),Vec<usize>>=HashMap::with_capacity(particles.len());
        for (i,p) in pos.iter().enumerate(){grid.entry((cell3(p[0]),cell3(p[1]),cell3(p[2]))).or_default().push(i);}
        let mut next_vel=vel.clone();
        for i in 0..pos.len(){
            let p=pos[i]; let gx=cell3(p[0]);let gy=cell3(p[1]);let gz=cell3(p[2]);
            let mut force=[drive[0]*0.0015-p[0]*0.0008,drive[1]*0.0015-p[1]*0.0008,drive[2]*0.0015-p[2]*0.0008];
            for dx in -1..=1 {for dy in -1..=1 {for dz in -1..=1 {
                if let Some(neighbors)=grid.get(&(gx+dx,gy+dy,gz+dz)){for &j in neighbors {
                    if i==j {continue;}
                    let delta=[p[0]-pos[j][0],p[1]-pos[j][1],p[2]-pos[j][2]];
                    let d2=delta[0]*delta[0]+delta[1]*delta[1]+delta[2]*delta[2];
                    if d2 < CELL*CELL {
                        let direction=if d2<=1.0e-7 {
                            let low=particles[i].id.min(particles[j].id);let high=particles[i].id.max(particles[j].id);
                            let hash=low.wrapping_mul(0x9E37_79B9)^high.wrapping_mul(0x85EB_CA6B);
                            let axes=[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]];
                            let axis=axes[(hash as usize)%3];let sign=if particles[i].id<particles[j].id{1.0}else{-1.0};
                            [axis[0]*sign,axis[1]*sign,axis[2]*sign]
                        } else {let d=d2.sqrt();[delta[0]/d,delta[1]/d,delta[2]/d]};
                        let strength=repulsion*(1.0-(d2.sqrt()/CELL).min(1.0))*0.018/particles[i].weight.sqrt();
                        for axis in 0..3 {force[axis]+=direction[axis]*strength;}
                    }
                }}
            }}}
            for axis in 0..3 {next_vel[i][axis]=((vel[i][axis]+force[axis])*config.damping).clamp(-0.08,0.08);}
        }
        let mut next_pos=pos.clone();
        for i in 0..pos.len(){for axis in 0..3{
            next_pos[i][axis]=(pos[i][axis]+next_vel[i][axis]).clamp(-BOUNDS,BOUNDS);
            if next_pos[i][axis].abs()>=BOUNDS && next_pos[i][axis].signum()==next_vel[i][axis].signum(){next_vel[i][axis]*=-0.35;}
        }}
        pos=next_pos;vel=next_vel;
    }
    Ok(particles.iter().enumerate().map(|(i,p)|Particle3DOutput{
        id:p.id,x:pos[i][0],y:pos[i][1],z:pos[i][2],vx:vel[i][0],vy:vel[i][1],vz:vel[i][2]
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn integrates_all_three_axes_deterministically(){
        let p=[Particle3DInput{id:1,x:0.0,y:0.0,z:0.0,vx:0.0,vy:0.0,vz:0.0,weight:1.0}];
        let c=Motion3DConfig{bullish:1.0,bearish:-0.5,structural:0.75,iterations:20,..Default::default()};
        let a=simulate_3d(&p,c).unwrap();let b=simulate_3d(&p,c).unwrap();
        assert_eq!(a,b);assert!(a[0].x>0.0&&a[0].y<0.0&&a[0].z>0.0);
    }
    #[test] fn separates_coincident_particles_without_nan(){
        let p=[Particle3DInput{id:1,x:0.0,y:0.0,z:0.0,weight:1.0,..zero()},Particle3DInput{id:2,x:0.0,y:0.0,z:0.0,weight:1.0,..zero()}];
        let out=simulate_3d(&p,Motion3DConfig{repulsion:0.25,iterations:12,..Default::default()}).unwrap();
        assert_ne!((out[0].x,out[0].y,out[0].z),(out[1].x,out[1].y,out[1].z));
        assert!(out.iter().all(|v|[v.x,v.y,v.z,v.vx,v.vy,v.vz].iter().all(|x|x.is_finite())));
    }
    fn zero()->Particle3DInput{Particle3DInput{id:0,x:0.0,y:0.0,z:0.0,vx:0.0,vy:0.0,vz:0.0,weight:1.0}}
    #[test] fn rejects_duplicate_ids_and_bad_config(){
        let p=[zero(),zero()];assert_eq!(simulate_3d(&p,Motion3DConfig::default()).unwrap_err(),Motion3DError::DuplicateParticleId);
        assert_eq!(simulate_3d(&[],Motion3DConfig{damping:2.0,..Default::default()}).unwrap_err(),Motion3DError::InvalidConfig);
    }
}
