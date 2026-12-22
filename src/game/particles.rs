//! Particles: sparks, coins, smoke, rain and snow. A [`ParticleEmitter`]
//! says how particles are born and how they change over their lives; a
//! [`ParticleSystem`] holds the live ones in a pool of a fixed capacity,
//! steps them, and draws them into a [`Scene`].
//!
//! A system has its own seeded random numbers and no clock: the same seed
//! and the same steps give the same particles, so a test or a `--selftest`
//! reproduces a frame exactly.

use crate::game::SpriteSheet;
use crate::geometry::{Point, Rect, Size, Vec2};
use crate::render::{BlendMode, Color, ImageOptions, Pixmap, Scene};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::{Arc, OnceLock};

/// Where an emitter's particles are born, about the system's
/// [`position`](ParticleSystem::position).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EmitShape {
    /// At the position itself.
    #[default]
    Point,
    /// Anywhere in a rect of this size centered on the position (a zero
    /// height makes a line: the top of the screen, for snow).
    Rect(Size),
    /// Anywhere in a disc of this radius about the position.
    Circle(f64),
}

/// What a particle is drawn as.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub enum ParticleLook {
    /// A filled square, turned by the particle's rotation. Upright (no
    /// rotation or spin, or [`pixel_art`](ParticleEmitter::pixel_art)) it
    /// is the cheapest: a solid rect.
    #[default]
    Square,
    /// A filled disc.
    Circle,
    /// A region of an image, tinted by the particle's color and turned by
    /// its rotation. With several frames, they play once over the
    /// particle's life. See [`ParticleLook::sprite`].
    Sprite {
        /// The image the frames are cut from.
        image: Arc<Pixmap>,
        /// The frames, as rects in the image's pixels.
        frames: Vec<Rect>,
    },
}

impl ParticleLook {
    /// Frames of `sheet`, by number (those the sheet doesn't have are left
    /// out): one for a still particle, several to animate it over its life.
    /// Particles drawn from one sheet share its texture, as sprites do.
    pub fn sprite(sheet: &SpriteSheet, frames: impl IntoIterator<Item = usize>) -> Self {
        ParticleLook::Sprite {
            image: sheet.image().clone(),
            frames: frames.into_iter().filter_map(|f| sheet.frame(f)).collect(),
        }
    }
}

/// How particles are born and how they change over their lives.
///
/// Lengths are in the units of the scene the system draws into, times in
/// seconds, angles in radians clockwise on screen from the x axis (so
/// `-FRAC_PI_2` is up). Ranges are `(least, most)`: each particle draws its
/// own value between the two.
///
/// ```
/// use stipple::game::{ParticleEmitter, ParticleSystem};
/// use stipple::geometry::Point;
/// use stipple::render::Color;
///
/// // Sparks thrown up and out, falling back, fading from yellow to nothing.
/// let sparks = ParticleEmitter::new()
///     .lifetime(0.4, 0.8)
///     .direction(-std::f64::consts::FRAC_PI_2, 1.2)
///     .speed(80.0, 160.0)
///     .gravity(300.0)
///     .size(4.0, 1.0)
///     .fade(Color::rgb(255, 230, 90), Color::rgba(255, 120, 0, 0));
/// let mut system = ParticleSystem::new(sparks, 64).seed(7);
/// system.position = Point::new(100.0, 80.0);
/// system.burst(20);
/// assert_eq!(system.len(), 20);
/// while system.is_alive() {
///     system.step(1.0 / 60.0);
/// }
/// assert!(system.is_empty());
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ParticleEmitter {
    /// Particles born per second while the system is emitting (0: only
    /// [`burst`](ParticleSystem::burst)s).
    pub rate: f64,
    /// How long a particle lives.
    pub lifetime: (f64, f64),
    /// The direction particles set off in.
    pub angle: f64,
    /// The arc, centered on [`angle`](Self::angle), their directions are
    /// spread over (`TAU`: every direction).
    pub spread: f64,
    /// Their speed as they set off, per second.
    pub speed: (f64, f64),
    /// A constant acceleration (gravity, wind), per second squared.
    pub acceleration: Vec2,
    /// How fast a particle loses its speed: the fraction lost per second
    /// while it is small (0: none).
    pub drag: f64,
    /// A particle's size (a square's side, a disc's diameter, a sprite's
    /// width) when it is born and when it dies.
    pub size: (f64, f64),
    /// How much sizes vary: each particle's size is multiplied by a number
    /// between `1.0 - size_variation` and 1.
    pub size_variation: f64,
    /// The color over a particle's life, as stops spread evenly from birth
    /// to death (one: a constant color; none: white). A sprite is tinted by
    /// it; its alpha fades the particle.
    pub colors: Vec<Color>,
    /// The angle a particle is born turned by (squares and sprites; a disc
    /// looks the same turned).
    pub rotation: (f64, f64),
    /// How fast it turns, per second.
    pub spin: (f64, f64),
    /// Where particles are born.
    pub shape: EmitShape,
    /// What they are drawn as.
    pub look: ParticleLook,
    /// Sample sprites nearest-neighbor (hard pixels).
    pub nearest: bool,
    /// Draw upright particles on whole units, at least one across: pixel
    /// art that doesn't shimmer, and the renderers' fastest paths. Squares
    /// are kept upright, whatever their rotation.
    pub snap: bool,
    /// How the particles are combined with what is under them
    /// ([`BlendMode::Normal`]: drawn over it; [`BlendMode::Add`] for fire,
    /// sparks and glows, which brighten it and each other).
    pub blend: BlendMode,
}

impl Default for ParticleEmitter {
    fn default() -> Self {
        Self::new()
    }
}

impl ParticleEmitter {
    /// White squares of 4 units living one second, born at a point and
    /// going nowhere, none per second: set what differs.
    pub fn new() -> Self {
        Self {
            rate: 0.0,
            lifetime: (1.0, 1.0),
            angle: 0.0,
            spread: 0.0,
            speed: (0.0, 0.0),
            acceleration: Vec2::ZERO,
            drag: 0.0,
            size: (4.0, 4.0),
            size_variation: 0.0,
            colors: Vec::new(),
            rotation: (0.0, 0.0),
            spin: (0.0, 0.0),
            shape: EmitShape::Point,
            look: ParticleLook::Square,
            nearest: false,
            snap: false,
            blend: BlendMode::Normal,
        }
    }

    /// `per_second` particles a second while the system is emitting.
    pub fn rate(mut self, per_second: f64) -> Self {
        self.rate = per_second;
        self
    }

    /// Particles live between `least` and `most` seconds.
    pub fn lifetime(mut self, least: f64, most: f64) -> Self {
        self.lifetime = (least, most);
        self
    }

    /// Particles set off toward `angle`, spread over an arc of `spread`
    /// centered on it.
    pub fn direction(mut self, angle: f64, spread: f64) -> Self {
        self.angle = angle;
        self.spread = spread;
        self
    }

    /// Particles set off at between `least` and `most` units a second.
    pub fn speed(mut self, least: f64, most: f64) -> Self {
        self.speed = (least, most);
        self
    }

    /// Accelerate particles by `acceleration` (units per second squared).
    pub fn acceleration(mut self, acceleration: Vec2) -> Self {
        self.acceleration = acceleration;
        self
    }

    /// Accelerate particles downward by `g` (upward if negative).
    pub fn gravity(self, g: f64) -> Self {
        self.acceleration(Vec2::new(0.0, g))
    }

    /// Slow particles down (see [`drag`](Self::drag)).
    pub fn drag(mut self, drag: f64) -> Self {
        self.drag = drag;
        self
    }

    /// Particles are `start` across when born and `end` when they die.
    pub fn size(mut self, start: f64, end: f64) -> Self {
        self.size = (start, end);
        self
    }

    /// Vary sizes by up to `variation` (`0.0..=1.0`).
    pub fn size_variation(mut self, variation: f64) -> Self {
        self.size_variation = variation;
        self
    }

    /// One color for the whole life.
    pub fn color(mut self, color: Color) -> Self {
        self.colors = vec![color];
        self
    }

    /// From `start` at birth to `end` at death (an `end` with no alpha
    /// fades the particle out).
    pub fn fade(mut self, start: Color, end: Color) -> Self {
        self.colors = vec![start, end];
        self
    }

    /// Through `colors`, spread evenly over the life.
    pub fn gradient(mut self, colors: impl IntoIterator<Item = Color>) -> Self {
        self.colors = colors.into_iter().collect();
        self
    }

    /// Particles are born turned by between `least` and `most` radians.
    pub fn rotation(mut self, least: f64, most: f64) -> Self {
        self.rotation = (least, most);
        self
    }

    /// Particles turn by between `least` and `most` radians a second.
    pub fn spin(mut self, least: f64, most: f64) -> Self {
        self.spin = (least, most);
        self
    }

    /// Where particles are born.
    pub fn shape(mut self, shape: EmitShape) -> Self {
        self.shape = shape;
        self
    }

    /// What particles are drawn as.
    pub fn look(mut self, look: ParticleLook) -> Self {
        self.look = look;
        self
    }

    /// Draw particles as discs.
    pub fn circles(self) -> Self {
        self.look(ParticleLook::Circle)
    }

    /// Draw particles as `frames` of `sheet` (see [`ParticleLook::sprite`]).
    pub fn sprite(self, sheet: &SpriteSheet, frames: impl IntoIterator<Item = usize>) -> Self {
        self.look(ParticleLook::sprite(sheet, frames))
    }

    /// For pixel art: sprites sampled nearest-neighbor, upright particles
    /// kept on whole units, and squares kept upright.
    pub fn pixel_art(mut self) -> Self {
        self.nearest = true;
        self.snap = true;
        self
    }

    /// Combine the particles with what is under them by `mode` (see
    /// [`blend`](Self::blend)). A system draws all its particles in one
    /// [blend scope](Scene::push_blend).
    pub fn blend(mut self, mode: BlendMode) -> Self {
        self.blend = mode;
        self
    }

    /// Particles that add their light to what is under them and to each
    /// other ([`BlendMode::Add`]): fire, sparks, glows. Black adds nothing,
    /// so a color fading to black fades out, as one fading to no alpha does.
    pub fn additive(self) -> Self {
        self.blend(BlendMode::Add)
    }

    /// Every length multiplied by `k` (speeds, the acceleration, sizes and
    /// the shape): a preset made for a window, at a 320×180 frame's scale.
    pub fn scaled(mut self, k: f64) -> Self {
        self.speed = (self.speed.0 * k, self.speed.1 * k);
        self.acceleration = self.acceleration * k;
        self.size = (self.size.0 * k, self.size.1 * k);
        self.shape = match self.shape {
            EmitShape::Point => EmitShape::Point,
            EmitShape::Rect(s) => EmitShape::Rect(Size::new(s.width * k, s.height * k)),
            EmitShape::Circle(r) => EmitShape::Circle(r * k),
        };
        self
    }

    /// A preset: sparks thrown every way, falling and fading, adding their
    /// light to what is under them ([`additive`](Self::additive);
    /// `.blend(BlendMode::Normal)` draws them over it instead). It emits
    /// nothing by itself: call [`ParticleSystem::burst`].
    pub fn burst() -> Self {
        Self::new()
            .lifetime(0.4, 0.9)
            .direction(0.0, TAU)
            .speed(60.0, 220.0)
            .gravity(320.0)
            .drag(1.5)
            .size(6.0, 2.0)
            .size_variation(0.4)
            .gradient([
                Color::rgb(255, 244, 180),
                Color::rgb(255, 196, 60),
                Color::rgba(255, 110, 20, 0),
            ])
            .additive()
    }

    /// A preset: a jet thrown upward that falls back.
    pub fn fountain() -> Self {
        Self::new()
            .rate(90.0)
            .lifetime(0.9, 1.4)
            .direction(-FRAC_PI_2, 0.5)
            .speed(190.0, 260.0)
            .gravity(420.0)
            .size(5.0, 3.0)
            .fade(Color::rgb(190, 230, 255), Color::rgba(60, 130, 230, 0))
    }

    /// A preset: slow grey puffs that rise, grow and fade.
    pub fn smoke() -> Self {
        Self::new()
            .rate(14.0)
            .lifetime(1.5, 2.5)
            .direction(-FRAC_PI_2, 0.6)
            .speed(15.0, 35.0)
            .acceleration(Vec2::new(0.0, -12.0))
            .drag(0.5)
            .size(8.0, 28.0)
            .size_variation(0.3)
            .fade(Color::rgba(120, 120, 128, 150), Color::rgba(90, 90, 96, 0))
            .circles()
    }

    /// A preset: flakes falling from a line `width` across (put the
    /// system's position at the middle of the top of the view).
    pub fn snow(width: f64) -> Self {
        Self::new()
            .rate((width / 12.0).max(1.0))
            .lifetime(7.0, 10.0)
            .direction(FRAC_PI_2, 0.5)
            .speed(25.0, 45.0)
            .size(3.0, 3.0)
            .size_variation(0.5)
            .color(Color::rgba(255, 255, 255, 220))
            .shape(EmitShape::Rect(Size::new(width, 0.0)))
    }

    /// The color at `t` (`0.0..=1.0`) of a life.
    fn color_at(&self, t: f64) -> Color {
        match self.colors.as_slice() {
            [] => Color::WHITE,
            [one] => *one,
            stops => {
                let x = t.clamp(0.0, 1.0) * (stops.len() - 1) as f64;
                let i = (x as usize).min(stops.len() - 2);
                stops[i].mix(stops[i + 1], x - i as f64)
            }
        }
    }
}

/// A 1×1 white image, shared by every turned square (one texture on a GPU).
fn white_texel() -> &'static Arc<Pixmap> {
    static TEXEL: OnceLock<Arc<Pixmap>> = OnceLock::new();
    TEXEL.get_or_init(|| {
        Arc::new(Pixmap::from_rgba8(
            crate::geometry::PhysicalSize::new(1, 1),
            vec![255; 4],
        ))
    })
}

/// One live particle of a [`ParticleSystem`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// Where its center is.
    pub position: Point,
    /// Its velocity, per second.
    pub velocity: Vec2,
    /// Seconds since it was born.
    pub age: f64,
    /// Seconds it lives.
    pub lifetime: f64,
    /// The angle it is turned by.
    pub rotation: f64,
    /// How fast it turns, per second.
    pub spin: f64,
    /// Its own multiple of the emitter's size.
    pub scale: f64,
}

impl Particle {
    /// How far through its life it is, from 0 to 1.
    pub fn progress(&self) -> f64 {
        (self.age / self.lifetime).clamp(0.0, 1.0)
    }

    /// Move it `dt` seconds on.
    fn advance(&mut self, e: &ParticleEmitter, dt: f64) {
        self.age += dt;
        self.velocity = self.velocity + e.acceleration * dt;
        if e.drag > 0.0 {
            // Implicit, so a large drag or step slows it and never turns it
            // around.
            self.velocity = self.velocity / (1.0 + e.drag * dt);
        }
        self.position = self.position + self.velocity * dt;
        self.rotation += self.spin * dt;
    }
}

/// A small repeatable random number generator (SplitMix64).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `0.0..1.0`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Between the two ends of `range`.
    fn between(&mut self, range: (f64, f64)) -> f64 {
        range.0 + (range.1 - range.0) * self.unit()
    }
}

/// Live particles: born from a [`ParticleEmitter`], stepped, and drawn.
///
/// The pool is allocated once, for `capacity` particles: stepping and
/// bursting allocate nothing, and a particle due when the pool is full
/// isn't born. Step it with the game's fixed `dt`
/// ([`FixedStep`](crate::game::FixedStep)); ask [`is_alive`](Self::is_alive)
/// whether there is anything left to step and draw, so a game where nothing
/// moves asks for no frames.
///
/// ```
/// use stipple::game::{ParticleEmitter, ParticleSystem};
/// use stipple::geometry::{Point, Size};
/// use stipple::render::Scene;
///
/// let mut smoke = ParticleSystem::new(ParticleEmitter::smoke(), 128);
/// smoke.position = Point::new(160.0, 120.0);
/// for _ in 0..120 {
///     smoke.step(1.0 / 60.0);
/// }
/// let mut scene = Scene::new(Size::new(320.0, 180.0));
/// let drawn = smoke.draw(&mut scene);
/// assert_eq!(drawn, smoke.len());
/// // The same seed and steps: the same particles.
/// let mut again = ParticleSystem::new(ParticleEmitter::smoke(), 128);
/// again.position = Point::new(160.0, 120.0);
/// for _ in 0..120 {
///     again.step(1.0 / 60.0);
/// }
/// assert_eq!(smoke.particles(), again.particles());
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ParticleSystem {
    /// How particles are born and change. It can be changed at any time:
    /// live particles follow the new acceleration, sizes and colors.
    pub emitter: ParticleEmitter,
    /// Where particles are born (move it to trail something).
    pub position: Point,
    /// Whether the emitter's [`rate`](ParticleEmitter::rate) is running
    /// (bursts work either way).
    pub emitting: bool,
    particles: Vec<Particle>,
    capacity: usize,
    rng: Rng,
    /// The fraction of a particle the rate has earned so far.
    pending: f64,
    /// The length of the last step, for
    /// [`draw_interpolated`](Self::draw_interpolated).
    last_dt: f64,
}

impl ParticleSystem {
    /// A system of at most `capacity` particles at once, emitting, at the
    /// origin, with a fixed seed.
    pub fn new(emitter: ParticleEmitter, capacity: usize) -> Self {
        Self {
            emitter,
            position: Point::new(0.0, 0.0),
            emitting: true,
            particles: Vec::with_capacity(capacity),
            capacity,
            rng: Rng(0),
            pending: 0.0,
            last_dt: 0.0,
        }
    }

    /// Start the random numbers from `seed` (two systems with the same
    /// emitter and seed, stepped alike, are identical; give systems that
    /// run side by side different seeds).
    pub fn seed(mut self, seed: u64) -> Self {
        self.rng = Rng(seed);
        self
    }

    /// Born at `position`.
    pub fn at(mut self, position: Point) -> Self {
        self.position = position;
        self
    }

    /// The most particles alive at once.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// How many particles are alive.
    pub fn len(&self) -> usize {
        self.particles.len()
    }

    /// Whether no particle is alive.
    pub fn is_empty(&self) -> bool {
        self.particles.is_empty()
    }

    /// The live particles, oldest first (the order they are drawn in).
    pub fn particles(&self) -> &[Particle] {
        &self.particles
    }

    /// Whether there is anything to step or draw: a particle alive, or a
    /// rate still emitting. When it is false the system needs no frames.
    pub fn is_alive(&self) -> bool {
        !self.particles.is_empty() || (self.emitting && self.emitter.rate > 0.0)
    }

    /// Remove every particle (the random numbers carry on).
    pub fn clear(&mut self) {
        self.particles.clear();
        self.pending = 0.0;
    }

    /// Bear `count` particles now at the system's position, returning how
    /// many the pool had room for.
    pub fn burst(&mut self, count: usize) -> usize {
        self.burst_at(self.position, count)
    }

    /// Bear `count` particles now at `position` (the system's own position
    /// stays), returning how many the pool had room for: one system for
    /// every coin picked up.
    pub fn burst_at(&mut self, position: Point, count: usize) -> usize {
        let room = self.capacity - self.particles.len();
        let n = count.min(room);
        for _ in 0..n {
            if let Some(p) = self.spawn(position) {
                self.particles.push(p);
            }
        }
        n
    }

    /// Move every particle `dt` seconds on, remove those whose life is
    /// over, and bear what the rate owes for `dt` (each new particle
    /// already moved on by the part of the step it was alive for, so a
    /// stream is even whatever the step).
    pub fn step(&mut self, dt: f64) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.last_dt = dt;
        let e = &self.emitter;
        for p in &mut self.particles {
            p.advance(e, dt);
        }
        self.particles.retain(|p| p.age < p.lifetime);
        let rate = self.emitter.rate;
        if !self.emitting || !rate.is_finite() || rate <= 0.0 {
            return;
        }
        let before = self.pending;
        let total = before + rate * dt;
        let due = total.floor();
        self.pending = total - due;
        // Never more than the pool holds: the rest of a huge step's
        // particles would be dead or dropped anyway.
        let due = due.min(self.capacity as f64) as usize;
        for k in 1..=due {
            if self.particles.len() >= self.capacity {
                break;
            }
            // When in the step the k-th one was due.
            let born = ((k as f64 - before) / rate).clamp(0.0, dt);
            if let Some(mut p) = self.spawn(self.position) {
                p.advance(&self.emitter, dt - born);
                if p.age < p.lifetime {
                    self.particles.push(p);
                }
            }
        }
    }

    /// Step `seconds` in steps of `dt`: a system that should already be
    /// running when it is first seen (snow, a chimney's smoke).
    pub fn prewarm(&mut self, seconds: f64, dt: f64) {
        if !dt.is_finite() || dt <= 0.0 || !seconds.is_finite() {
            return;
        }
        let steps = (seconds / dt).round().max(0.0) as u64;
        for _ in 0..steps {
            self.step(dt);
        }
    }

    /// A new particle at `origin`, or none if it wouldn't live.
    fn spawn(&mut self, origin: Point) -> Option<Particle> {
        let e = &self.emitter;
        let rng = &mut self.rng;
        // Always the same draws in the same order, whatever the emitter.
        let lifetime = rng.between(e.lifetime);
        let angle = e.angle + (rng.unit() - 0.5) * e.spread;
        let speed = rng.between(e.speed);
        let rotation = rng.between(e.rotation);
        let spin = rng.between(e.spin);
        let scale = 1.0 - e.size_variation.clamp(0.0, 1.0) * rng.unit();
        let (u, v) = (rng.unit(), rng.unit());
        let offset = match e.shape {
            EmitShape::Point => Vec2::ZERO,
            EmitShape::Rect(s) => Vec2::new((u - 0.5) * s.width, (v - 0.5) * s.height),
            EmitShape::Circle(r) => {
                // The square root spreads them evenly over the disc.
                let (d, a) = (r * u.sqrt(), v * TAU);
                Vec2::new(d * a.cos(), d * a.sin())
            }
        };
        if !lifetime.is_finite() || lifetime <= 0.0 {
            return None;
        }
        Some(Particle {
            position: origin + offset,
            velocity: Vec2::new(angle.cos() * speed, angle.sin() * speed),
            age: 0.0,
            lifetime,
            rotation,
            spin,
            scale,
        })
    }

    /// Draw the particles into `scene`, oldest first, returning how many
    /// were drawn (those with no size or no alpha left aren't).
    ///
    /// Each is one primitive: a solid rect (a turned square: a region of a
    /// shared white texel), a round rect, or an image region of the look's
    /// image, so on a GPU renderer the particles of a system batch as
    /// sprites from one sheet do. With a
    /// [blend mode](ParticleEmitter::blend) other than `Normal`, they are
    /// all in one [blend scope](Scene::push_blend): on a GPU, one change of
    /// state before the system's draw call and one after, whatever the
    /// number of particles. Draw it inside a
    /// [`Camera2D`](crate::game::Camera2D) for particles in the world.
    pub fn draw(&self, scene: &mut Scene) -> usize {
        self.draw_back(scene, 0.0)
    }

    /// [`draw`](Self::draw) the particles where they were between the last
    /// two steps: `alpha` is [`FixedStep::alpha`](crate::game::FixedStep::alpha),
    /// 0 for the state before the last [`step`](Self::step) and 1 for the
    /// state after it (what `draw` draws), so particles stepped at a fixed
    /// rate move smoothly on a display that refreshes faster or out of
    /// phase with it.
    ///
    /// Nothing is stepped and nothing kept: the system is the same after
    /// as before, and as one drawn with `draw`. Each particle is taken back
    /// along its velocity by the part of the last step still to come (its
    /// position was the last one plus its velocity times the step, so this
    /// is exactly the line between the two), its age, and with it its
    /// size, color and frame, and its rotation likewise. A particle born
    /// during the step is taken back no further than its birth; one that
    /// died in it is already gone, at most one step early.
    ///
    /// ```
    /// use std::time::Duration;
    /// use stipple::game::{FixedStep, ParticleEmitter, ParticleSystem};
    /// use stipple::geometry::Size;
    /// use stipple::render::Scene;
    ///
    /// let mut step = FixedStep::hz(60);
    /// let mut snow = ParticleSystem::new(ParticleEmitter::snow(320.0), 512);
    /// // Each frame: whole steps, then draw the fraction left over.
    /// for _ in 0..step.advance(Duration::from_millis(40)) {
    ///     snow.step(step.dt_secs());
    /// }
    /// let mut scene = Scene::new(Size::new(320.0, 180.0));
    /// snow.draw_interpolated(&mut scene, step.alpha());
    /// ```
    pub fn draw_interpolated(&self, scene: &mut Scene, alpha: f64) -> usize {
        // Not a number: as `draw`.
        let ahead = if alpha.is_nan() {
            1.0
        } else {
            alpha.clamp(0.0, 1.0)
        };
        self.draw_back(scene, self.last_dt * (1.0 - ahead))
    }

    /// Draw the particles as they were `back` seconds ago (no more than
    /// the last step), in the emitter's blend mode.
    fn draw_back(&self, scene: &mut Scene, back: f64) -> usize {
        let e = &self.emitter;
        // One scope for the whole system (a scope left empty draws nothing).
        let blended = e.blend != BlendMode::Normal;
        if blended {
            scene.push_blend(e.blend);
        }
        let drawn = self.draw_particles(scene, back);
        if blended {
            scene.pop_blend();
        }
        drawn
    }

    /// The particles' primitives as they were `back` seconds ago, in the
    /// blend mode `scene` is in.
    fn draw_particles(&self, scene: &mut Scene, back: f64) -> usize {
        let e = &self.emitter;
        let mut base = ImageOptions::new();
        if e.nearest {
            base = base.nearest();
        }
        let mut drawn = 0;
        for p in &self.particles {
            // The particle `back` ago, or at its birth if that is nearer.
            let mut p = *p;
            if back > 0.0 {
                let b = back.min(p.age);
                p.age -= b;
                p.position = p.position - p.velocity * b;
                p.rotation -= p.spin * b;
            }
            let t = p.progress();
            let color = e.color_at(t);
            let mut w = (e.size.0 + (e.size.1 - e.size.0) * t) * p.scale;
            if color.a == 0 || !w.is_finite() || w <= 0.0 {
                continue;
            }
            match &e.look {
                ParticleLook::Square if p.rotation != 0.0 && !e.snap => {
                    // A turned square: the white texel stretched over it,
                    // tinted. A region like a sprite's, so the software
                    // renderer draws it with its turned blit and a GPU
                    // batches it with the system's others (a turned path
                    // would be a draw of its own for each).
                    let rect =
                        Rect::from_xywh(p.position.x - w / 2.0, p.position.y - w / 2.0, w, w);
                    let opts = base.tint(color).rotate(p.rotation);
                    let texel = Rect::from_xywh(0.0, 0.0, 1.0, 1.0);
                    scene.draw_image_region(texel, rect, white_texel(), &opts);
                }
                ParticleLook::Square | ParticleLook::Circle => {
                    if e.snap {
                        w = w.round().max(1.0);
                    }
                    let (mut x, mut y) = (p.position.x - w / 2.0, p.position.y - w / 2.0);
                    if e.snap {
                        (x, y) = (x.round(), y.round());
                    }
                    let rect = Rect::from_xywh(x, y, w, w);
                    if matches!(e.look, ParticleLook::Circle) {
                        scene.fill_round_rect(rect, w / 2.0, color);
                    } else {
                        scene.fill_rect(rect, color);
                    }
                }
                ParticleLook::Sprite { image, frames } => {
                    if frames.is_empty() {
                        continue;
                    }
                    let i = ((t * frames.len() as f64) as usize).min(frames.len() - 1);
                    let src = frames[i];
                    if src.width() <= 0.0 || src.height() <= 0.0 {
                        continue;
                    }
                    let upright = p.rotation == 0.0;
                    if e.snap && upright {
                        w = w.round().max(1.0);
                    }
                    let mut h = w * src.height() / src.width();
                    let (mut x, mut y) = (p.position.x - w / 2.0, p.position.y - h / 2.0);
                    if e.snap && upright {
                        h = h.round().max(1.0);
                        (x, y) = (x.round(), y.round());
                    }
                    let opts = base.tint(color).rotate(p.rotation);
                    scene.draw_image_region(src, Rect::from_xywh(x, y, w, h), image, &opts);
                }
            }
            drawn += 1;
        }
        drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{PhysicalSize, ScaleFactor};
    use crate::render::SoftwareRenderer;

    const DT: f64 = 1.0 / 60.0;

    fn busy() -> ParticleEmitter {
        ParticleEmitter::burst()
            .rate(40.0)
            .rotation(0.0, 3.0)
            .spin(-2.0, 2.0)
            .shape(EmitShape::Circle(10.0))
    }

    #[test]
    fn the_same_seed_and_steps_give_the_same_particles() {
        let run = |seed: u64| {
            let mut s = ParticleSystem::new(busy(), 256)
                .seed(seed)
                .at(Point::new(50.0, 40.0));
            for i in 0..200 {
                if i % 30 == 0 {
                    s.burst(12);
                }
                s.position = Point::new(50.0 + i as f64, 40.0);
                s.step(DT);
            }
            s
        };
        let (a, b) = (run(42), run(42));
        assert!(a.len() > 20, "{} alive", a.len());
        assert_eq!(a.particles(), b.particles());
        assert_ne!(a.particles(), run(43).particles());
        // A clone carries on as the original does.
        let (mut a, mut c) = (a.clone(), a);
        for _ in 0..50 {
            a.step(DT);
            c.step(DT);
        }
        assert_eq!(a.particles(), c.particles());
    }

    #[test]
    fn a_rate_adds_up_across_steps() {
        // 25 a second at 60 Hz: 5 every 12 steps, none lost to rounding.
        let e = ParticleEmitter::new().rate(25.0).lifetime(100.0, 100.0);
        let mut s = ParticleSystem::new(e.clone(), 1000);
        let mut counts = Vec::new();
        for _ in 0..12 {
            s.step(DT);
            counts.push(s.len());
        }
        assert_eq!(counts, vec![0, 0, 1, 1, 2, 2, 2, 3, 3, 4, 4, 5]);
        for _ in 12..600 {
            s.step(DT);
        }
        let n = s.len() as i64;
        assert!((n - 250).abs() <= 1, "{n} after 10 s");
        // The same time in other steps: the same count.
        for dt in [1.0 / 144.0, 1.0 / 30.0, 0.25] {
            let mut s = ParticleSystem::new(e.clone(), 1000);
            s.prewarm(10.0, dt);
            let n = s.len() as i64;
            assert!((n - 250).abs() <= 1, "{n} with steps of {dt}");
        }
        // Less than one a step for many steps still comes.
        let mut s = ParticleSystem::new(e.rate(0.5), 10);
        for _ in 0..(4.1 * 60.0) as usize {
            s.step(DT);
        }
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn particles_born_within_a_step_are_spread_along_it() {
        // 4 in one step of a second, moving right at 100 a second: born at
        // 0.25, 0.5, 0.75 and 1.0, so 75, 50, 25 and 0 along.
        let e = ParticleEmitter::new()
            .rate(4.0)
            .lifetime(10.0, 10.0)
            .speed(100.0, 100.0);
        let mut s = ParticleSystem::new(e, 16);
        s.step(1.0);
        let xs: Vec<f64> = s.particles().iter().map(|p| p.position.x).collect();
        assert_eq!(xs, vec![75.0, 50.0, 25.0, 0.0]);
        let ages: Vec<f64> = s.particles().iter().map(|p| p.age).collect();
        assert_eq!(ages, vec![0.75, 0.5, 0.25, 0.0]);
    }

    #[test]
    fn particles_die_at_the_end_of_their_lives() {
        let e = ParticleEmitter::new().lifetime(0.5, 1.0);
        let mut s = ParticleSystem::new(e, 100);
        assert_eq!(s.burst(100), 100);
        for p in s.particles() {
            assert!((0.5..=1.0).contains(&p.lifetime), "{}", p.lifetime);
        }
        s.prewarm(0.4, DT);
        assert_eq!(s.len(), 100);
        s.prewarm(0.35, DT);
        assert!(s.len() < 100 && !s.is_empty(), "{} at 0.75 s", s.len());
        for p in s.particles() {
            assert!(p.age < p.lifetime && p.progress() > 0.7);
        }
        s.prewarm(0.3, DT);
        assert!(s.is_empty());
        // A life of no length is never born.
        let mut s = ParticleSystem::new(ParticleEmitter::new().lifetime(0.0, 0.0), 8);
        s.burst(8);
        assert!(s.is_empty());
    }

    #[test]
    fn the_pool_never_grows_past_its_capacity() {
        let e = ParticleEmitter::new().rate(1000.0).lifetime(0.5, 0.5);
        let mut s = ParticleSystem::new(e, 32);
        let held = s.particles().as_ptr();
        assert_eq!(s.burst(50), 32, "only what fits");
        assert_eq!(s.burst(1), 0);
        for _ in 0..300 {
            s.step(DT);
            assert!(s.len() <= 32);
            s.burst(5);
            assert!(s.len() <= 32);
        }
        assert_eq!(s.len(), 32);
        assert_eq!(s.capacity(), 32);
        // The pool is the one allocated at the start.
        assert_eq!(s.particles().as_ptr(), held);
        assert_eq!(s.particles.capacity(), 32);
        // A step far longer than a life doesn't overflow it either.
        s.step(1000.0);
        assert!(s.len() <= 32);
        // No room at all.
        let mut none = ParticleSystem::new(ParticleEmitter::fountain(), 0);
        none.burst(3);
        none.step(DT);
        assert!(none.is_empty());
    }

    #[test]
    fn a_system_is_alive_while_it_emits_or_holds_particles() {
        // Bursts only: alive until the last particle dies.
        let mut s = ParticleSystem::new(ParticleEmitter::burst(), 64);
        assert!(!s.is_alive(), "nothing yet");
        s.burst(10);
        assert!(s.is_alive());
        s.prewarm(1.0, DT);
        assert!(!s.is_alive() && s.is_empty());
        // A rate: alive from the start, and until its particles die once
        // it is stopped.
        let mut s = ParticleSystem::new(ParticleEmitter::fountain(), 256);
        assert!(s.is_alive());
        s.prewarm(0.5, DT);
        s.emitting = false;
        let n = s.len();
        assert!(n > 0 && s.is_alive());
        s.step(DT);
        assert!(s.len() <= n, "no more are born");
        s.prewarm(2.0, DT);
        assert!(!s.is_alive());
        // Stepping by nothing, or by nonsense, changes nothing.
        let mut s = ParticleSystem::new(ParticleEmitter::smoke(), 64);
        s.prewarm(1.0, DT);
        let before = s.particles().to_vec();
        s.step(0.0);
        s.step(-1.0);
        s.step(f64::NAN);
        assert_eq!(s.particles(), &before[..]);
        s.clear();
        assert!(s.is_empty() && s.is_alive(), "still emitting");
    }

    #[test]
    fn velocity_gravity_drag_and_shapes() {
        // Straight up at 60 a second with gravity 120: at rest after 0.5 s.
        let e = ParticleEmitter::new()
            .lifetime(5.0, 5.0)
            .direction(-FRAC_PI_2, 0.0)
            .speed(60.0, 60.0)
            .gravity(120.0);
        let mut s = ParticleSystem::new(e.clone(), 4);
        s.burst(1);
        s.prewarm(0.5, 1.0 / 240.0);
        let p = s.particles()[0];
        assert!(p.velocity.dy.abs() < 1e-9 && p.velocity.dx.abs() < 1e-9);
        assert!((p.position.y + 15.0).abs() < 0.2, "{}", p.position.y);
        // Drag only ever slows.
        let mut s = ParticleSystem::new(e.gravity(0.0).drag(3.0), 4);
        s.burst(1);
        let mut last = 60.0;
        for _ in 0..120 {
            s.step(DT);
            let v = -s.particles()[0].velocity.dy;
            assert!(v > 0.0 && v < last);
            last = v;
        }
        assert!(last < 1.0, "{last}");
        // Shapes: inside the rect and the disc, and spread over them.
        let at = Point::new(100.0, 50.0);
        let rect = EmitShape::Rect(Size::new(40.0, 0.0));
        let mut s = ParticleSystem::new(ParticleEmitter::new().shape(rect), 200).at(at);
        s.burst(200);
        let xs: Vec<f64> = s.particles().iter().map(|p| p.position.x).collect();
        assert!(xs.iter().all(|x| (80.0..=120.0).contains(x)));
        assert!(xs.iter().any(|x| *x < 90.0) && xs.iter().any(|x| *x > 110.0));
        assert!(s.particles().iter().all(|p| p.position.y == 50.0));
        let disc = EmitShape::Circle(10.0);
        let mut s = ParticleSystem::new(ParticleEmitter::new().shape(disc), 200).at(at);
        s.burst(200);
        let far = |p: &Particle| (p.position - at).dx.hypot((p.position - at).dy);
        assert!(s.particles().iter().all(|p| far(p) <= 10.0 + 1e-9));
        assert!(s.particles().iter().any(|p| far(p) > 7.0));
        // A spread stays within its arc.
        let e = ParticleEmitter::new().direction(0.0, 1.0).speed(10.0, 20.0);
        let mut s = ParticleSystem::new(e, 200);
        s.burst(200);
        for p in s.particles() {
            let (a, v) = (p.velocity.dy.atan2(p.velocity.dx), p.velocity);
            assert!(a.abs() <= 0.5 + 1e-9, "{a}");
            assert!((10.0..=20.0 + 1e-9).contains(&v.dx.hypot(v.dy)));
        }
    }

    #[test]
    fn colors_run_through_their_stops() {
        let (r, g, b) = (
            Color::rgb(255, 0, 0),
            Color::rgb(0, 255, 0),
            Color::rgba(0, 0, 255, 0),
        );
        let e = ParticleEmitter::new().gradient([r, g, b]);
        assert_eq!(e.color_at(0.0), r);
        assert_eq!(e.color_at(0.5), g);
        assert_eq!(e.color_at(1.0), b);
        assert_eq!(e.color_at(0.75), g.mix(b, 0.5));
        assert_eq!(ParticleEmitter::new().color_at(0.3), Color::WHITE);
        assert_eq!(ParticleEmitter::new().color(g).color_at(0.9), g);
        // Scaling a preset scales its lengths, not its times.
        let (a, k) = (
            ParticleEmitter::snow(320.0),
            ParticleEmitter::snow(320.0).scaled(0.25),
        );
        assert_eq!(k.speed, (a.speed.0 / 4.0, a.speed.1 / 4.0));
        assert_eq!(k.shape, EmitShape::Rect(Size::new(80.0, 0.0)));
        assert_eq!((k.lifetime, k.rate), (a.lifetime, a.rate));
    }

    // Drawing, through the software renderer, as `draw_tests.rs` does (set
    // `STIPPLE_DUMP=dir` to write each frame there as a PNG).

    fn render(name: &str, scene: Scene) -> Pixmap {
        let out = SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY);
        if let Ok(dir) = std::env::var("STIPPLE_DUMP") {
            out.save_png(format!("{dir}/particles_{name}.png"))
                .expect("write");
        }
        out
    }

    fn px(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        pm.pixel(x, y).expect("in range")
    }

    #[test]
    fn squares_are_drawn_at_their_size_and_color_over_life() {
        // One particle moving right at 10 a second, 4 across shrinking to 2,
        // red turning blue.
        let e = ParticleEmitter::new()
            .lifetime(2.0, 2.0)
            .speed(10.0, 10.0)
            .size(4.0, 2.0)
            .fade(Color::rgb(255, 0, 0), Color::rgb(0, 0, 255))
            .pixel_art();
        let mut s = ParticleSystem::new(e, 4).at(Point::new(4.0, 4.0));
        s.burst(1);
        let mut scene = Scene::new(Size::new(32.0, 8.0));
        assert_eq!(s.draw(&mut scene), 1);
        assert_eq!(scene.primitive_count(), 1);
        let out = render("square_born", scene);
        for (x, y) in [(2, 2), (5, 5)] {
            assert_eq!(px(&out, x, y), [255, 0, 0, 255], "{x},{y}");
        }
        for (x, y) in [(1, 2), (6, 5), (2, 6)] {
            assert_eq!(px(&out, x, y), [0, 0, 0, 255], "{x},{y}");
        }
        // Half its life on: at x = 14, 3 across, half way to blue.
        s.prewarm(1.0, 1.0 / 64.0);
        let mut scene = Scene::new(Size::new(32.0, 8.0));
        s.draw(&mut scene);
        let out = render("square_half", scene);
        assert_eq!(px(&out, 14, 4), [128, 0, 128, 255]);
        let lit = (0..32).filter(|&x| px(&out, x, 4)[0] > 0).count();
        assert_eq!(lit, 3);
        // Its life over: nothing.
        s.prewarm(1.0, 1.0 / 64.0);
        let mut scene = Scene::new(Size::new(32.0, 8.0));
        assert_eq!(s.draw(&mut scene), 0);
        assert_eq!(scene.primitive_count(), 0);
    }

    #[test]
    fn sprites_play_their_frames_over_life_tinted() {
        // A 4×2 sheet of two 2×2 frames: white, then grey.
        let mut data = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 255 } else { 100 };
                data.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let image = Arc::new(Pixmap::from_rgba8(PhysicalSize::new(4, 2), data));
        let sheet = SpriteSheet::grid(image.clone(), 2, 2);
        let e = ParticleEmitter::new()
            .lifetime(1.0, 1.0)
            .size(4.0, 4.0)
            .color(Color::rgb(255, 128, 0))
            .sprite(&sheet, [0, 1, 9])
            .pixel_art();
        let ParticleLook::Sprite { frames, .. } = &e.look else {
            panic!("a sprite look");
        };
        assert_eq!(frames.len(), 2, "the sheet has no frame 9");
        let mut s = ParticleSystem::new(e, 8);
        s.burst_at(Point::new(4.0, 4.0), 1);
        s.prewarm(0.75, 1.0 / 64.0);
        s.burst_at(Point::new(12.0, 4.0), 1);
        let mut scene = Scene::new(Size::new(16.0, 8.0));
        assert_eq!(s.draw(&mut scene), 2);
        assert_eq!(scene.primitive_count(), 2);
        // Both are regions of the one image: nothing else for a GPU
        // renderer to upload, and one texture to batch them on.
        for cmd in scene.commands() {
            match cmd {
                crate::render::DrawCmd::ImageRegion { image: i, .. } => {
                    assert!(Arc::ptr_eq(i, &image));
                }
                other => panic!("not a region: {other:?}"),
            }
        }
        let out = render("sprites", scene);
        // The old one shows its second frame (grey), the new one its first,
        // both tinted orange, each 4×4.
        assert_eq!(px(&out, 3, 3), [100, 50, 0, 255]);
        assert_eq!(px(&out, 11, 3), [255, 128, 0, 255]);
        assert_eq!(px(&out, 13, 5), [255, 128, 0, 255]);
        assert_eq!(px(&out, 14, 4), [0, 0, 0, 255]);
        assert_eq!(px(&out, 7, 4), [0, 0, 0, 255]);
    }

    #[test]
    fn a_fading_disc_is_round_and_translucent() {
        let e = ParticleEmitter::new()
            .lifetime(1.0, 1.0)
            .size(12.0, 12.0)
            .fade(Color::WHITE, Color::rgba(255, 255, 255, 0))
            .circles();
        let mut s = ParticleSystem::new(e, 2).at(Point::new(8.0, 8.0));
        s.burst(1);
        s.prewarm(0.5, 1.0 / 64.0);
        let mut scene = Scene::new(Size::new(16.0, 16.0));
        assert_eq!(s.draw(&mut scene), 1);
        let out = render("disc", scene);
        let [v, _, _, _] = px(&out, 8, 8);
        assert!((120..=136).contains(&v), "half faded: {v}");
        assert_eq!(px(&out, 2, 2), [0, 0, 0, 255], "outside the disc");
        assert_eq!(px(&out, 8, 1), [0, 0, 0, 255]);
        assert!(px(&out, 8, 3)[0] > 100);
    }

    #[test]
    fn the_presets_run_and_draw() {
        let presets = [
            ("burst", ParticleEmitter::burst()),
            ("fountain", ParticleEmitter::fountain()),
            ("smoke", ParticleEmitter::smoke()),
            ("snow", ParticleEmitter::snow(160.0)),
        ];
        for (name, e) in presets {
            let mut s = ParticleSystem::new(e, 512)
                .seed(3)
                .at(Point::new(80.0, 60.0));
            s.burst(40);
            s.prewarm(0.3, DT);
            assert!(!s.is_empty(), "{name}");
            let mut scene = Scene::new(Size::new(160.0, 120.0));
            let drawn = s.draw(&mut scene);
            assert!(drawn > 0 && drawn <= s.len(), "{name}");
            // One more for a blend scope, which the scene holds as one.
            let scope = usize::from(s.emitter.blend != BlendMode::Normal);
            assert_eq!(scope, usize::from(name == "burst"), "{name}");
            assert_eq!(scene.primitive_count(), drawn + scope, "{name}");
            let out = render(name, scene);
            let lit = (0..120)
                .flat_map(|y| (0..160).map(move |x| (x, y)))
                .filter(|&(x, y)| px(&out, x, y) != [0, 0, 0, 255])
                .count();
            assert!(lit > 20, "{name}: {lit} pixels");
        }
    }

    /// One still square of `color`, 4 across, at (4, 4).
    fn one_square(color: Color) -> ParticleEmitter {
        ParticleEmitter::new()
            .lifetime(1.0, 1.0)
            .color(color)
            .pixel_art()
    }

    #[test]
    fn additive_particles_brighten_what_is_under_them() {
        let grey = Color::rgb(100, 100, 100);
        let frame = |e: ParticleEmitter| {
            let mut s = ParticleSystem::new(e, 4);
            s.burst_at(Point::new(4.0, 4.0), 1);
            // A second one over half of the first.
            s.burst_at(Point::new(6.0, 4.0), 1);
            let mut scene = Scene::new(Size::new(16.0, 8.0));
            scene.fill_rect(Rect::from_xywh(0.0, 0.0, 16.0, 8.0), grey);
            assert_eq!(s.draw(&mut scene), 2);
            // What is drawn after the system is drawn normally again.
            scene.fill_rect(Rect::from_xywh(12.0, 0.0, 4.0, 8.0), Color::rgb(1, 2, 3));
            scene
        };
        let color = Color::rgb(50, 60, 0);
        assert_eq!(one_square(color).blend, BlendMode::Normal);
        let over = render("blend_normal", frame(one_square(color)));
        assert_eq!(px(&over, 3, 4), [50, 60, 0, 255], "drawn over the grey");
        assert_eq!(px(&over, 5, 4), [50, 60, 0, 255]);
        assert_eq!(px(&over, 10, 4), [100, 100, 100, 255]);
        let e = one_square(color).additive();
        assert_eq!(e.blend, BlendMode::Add);
        let add = render("blend_add", frame(e));
        assert_eq!(px(&add, 3, 4), [150, 160, 100, 255], "added to the grey");
        assert_eq!(px(&add, 5, 4), [200, 220, 100, 255], "and to each other");
        assert_eq!(px(&add, 7, 4), [150, 160, 100, 255]);
        assert_eq!(px(&add, 10, 4), [100, 100, 100, 255], "nothing elsewhere");
        assert_eq!(px(&add, 13, 4), [1, 2, 3, 255], "the scope has ended");
        // Half the alpha adds half the light.
        let half = one_square(Color::rgba(50, 60, 0, 128)).additive();
        let add = render("blend_add_half", frame(half));
        assert_eq!(px(&add, 3, 4), [125, 130, 100, 255]);
        // Multiply darkens.
        let e = one_square(Color::rgb(128, 255, 0)).blend(BlendMode::Multiply);
        let mul = render("blend_multiply", frame(e));
        assert_eq!(px(&mul, 3, 4), [50, 100, 0, 255]);
        // A system with nothing to draw leaves no scope behind.
        let s = ParticleSystem::new(ParticleEmitter::burst(), 4);
        let mut scene = Scene::new(Size::new(16.0, 8.0));
        assert_eq!(s.draw(&mut scene), 0);
        assert_eq!(scene.primitive_count(), 0);
        assert!(!scene.has_effects());
    }

    #[test]
    fn squares_turn_with_their_rotation() {
        // A square 10 across at (10, 10), turned an eighth of a turn: a
        // diamond, its points 7.07 from the center, its sides 5 from it.
        let e = ParticleEmitter::new()
            .lifetime(1.0, 1.0)
            .size(10.0, 10.0)
            .color(Color::rgb(255, 128, 0))
            .rotation(TAU / 8.0, TAU / 8.0);
        let frame = |e: ParticleEmitter, name: &str| {
            let mut s = ParticleSystem::new(e, 2).at(Point::new(10.0, 10.0));
            s.burst(1);
            let mut scene = Scene::new(Size::new(20.0, 20.0));
            assert_eq!(s.draw(&mut scene), 1);
            assert_eq!(scene.primitive_count(), 1);
            let rect = matches!(scene.commands(), [crate::render::DrawCmd::Rect { .. }]);
            (render(name, scene), rect)
        };
        let orange = [255, 128, 0, 255];
        let black = [0, 0, 0, 255];
        let (out, rect) = frame(e.clone(), "square_turned");
        assert!(!rect, "not an upright rect");
        assert_eq!(px(&out, 10, 10), orange);
        // Along the axes it reaches past the upright square's sides…
        for (x, y) in [(4, 10), (15, 10), (10, 4), (10, 15)] {
            assert_eq!(px(&out, x, y), orange, "{x},{y}");
        }
        // …and its corners are cut.
        for (x, y) in [(5, 5), (14, 5), (5, 14), (14, 14), (1, 10), (10, 18)] {
            assert_eq!(px(&out, x, y), black, "{x},{y}");
        }
        // The same area as upright, near enough (antialiased edges).
        let light = |out: &Pixmap| -> u32 {
            (0..20)
                .flat_map(|y| (0..20).map(move |x| (x, y)))
                .map(|(x, y)| px(out, x, y)[0] as u32)
                .sum()
        };
        let area = light(&out) as f64 / 255.0;
        assert!((area - 100.0).abs() < 4.0, "{area}");
        // No rotation: the solid rect it always was.
        let (up, rect) = frame(e.clone().rotation(0.0, 0.0), "square_upright");
        assert!(rect);
        assert_eq!(light(&up), 100 * 255);
        assert_eq!(px(&up, 6, 6), orange);
        // Pixel art keeps squares upright whatever their rotation.
        let (art, rect) = frame(e.clone().pixel_art(), "square_pixel_art");
        assert!(rect);
        assert_eq!(art.as_bytes(), up.as_bytes());
        // Spin turns it as it ages: a quarter turn on from an eighth is a
        // diamond again, and an eighth on from none is one too.
        let spun = ParticleEmitter::new()
            .lifetime(2.0, 2.0)
            .size(10.0, 10.0)
            .color(Color::rgb(255, 128, 0))
            .spin(TAU / 8.0, TAU / 8.0);
        let mut s = ParticleSystem::new(spun, 2).at(Point::new(10.0, 10.0));
        s.burst(1);
        s.prewarm(1.0, 1.0 / 64.0);
        let mut scene = Scene::new(Size::new(20.0, 20.0));
        s.draw(&mut scene);
        let turned = render("square_spun", scene);
        assert_eq!(px(&turned, 15, 10), orange);
        assert_eq!(px(&turned, 5, 5), black);
        // Every turned square draws from the one image.
        let mut scene = Scene::new(Size::new(20.0, 20.0));
        let mut s = ParticleSystem::new(e, 4).at(Point::new(10.0, 10.0));
        s.burst(3);
        s.draw(&mut scene);
        for cmd in scene.commands() {
            match cmd {
                crate::render::DrawCmd::ImageRegion { image, .. } => {
                    assert!(Arc::ptr_eq(image, white_texel()));
                }
                other => panic!("not a region: {other:?}"),
            }
        }
    }

    /// The squares a scene holds, as (center x, center y, side).
    fn squares(scene: &Scene) -> Vec<(f64, f64, f64)> {
        scene
            .commands()
            .iter()
            .map(|c| match c {
                crate::render::DrawCmd::Rect { rect, .. } => (
                    rect.min_x() + rect.width() / 2.0,
                    rect.min_y() + rect.height() / 2.0,
                    rect.width(),
                ),
                other => panic!("not a rect: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn interpolated_drawing_lies_between_the_last_two_steps() {
        // One particle thrown right and falling, shrinking from 8 to 0 over
        // a second, stepped four times a second.
        let e = ParticleEmitter::new()
            .lifetime(1.0, 1.0)
            .speed(64.0, 64.0)
            .gravity(32.0)
            .drag(0.5)
            .size(8.0, 0.0);
        let mut s = ParticleSystem::new(e, 4).at(Point::new(10.0, 10.0));
        s.burst(1);
        let at = |s: &ParticleSystem, alpha: f64| {
            let mut scene = Scene::new(Size::new(100.0, 100.0));
            assert_eq!(s.draw_interpolated(&mut scene, alpha), 1);
            squares(&scene)[0]
        };
        // Not stepped yet: where it was born, whatever the fraction.
        assert_eq!(at(&s, 0.3), (10.0, 10.0, 8.0));
        s.step(0.25);
        let before = s.particles()[0];
        s.step(0.25);
        let after = s.particles()[0];
        let held = s.particles().to_vec();
        let close = |a: (f64, f64, f64), b: (f64, f64, f64)| {
            let d = (a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs();
            assert!(d < 1e-9, "{a:?} is not {b:?}");
        };
        // 0 is the state before the last step, 1 the state after it, and
        // between them the line from one to the other.
        let (p0, p1) = (before.position, after.position);
        close(at(&s, 0.0), (p0.x, p0.y, 6.0));
        close(at(&s, 1.0), (p1.x, p1.y, 4.0));
        for alpha in [0.25, 0.5, 0.9] {
            let x = p0.x + (p1.x - p0.x) * alpha;
            let y = p0.y + (p1.y - p0.y) * alpha;
            close(at(&s, alpha), (x, y, 6.0 - 2.0 * alpha));
        }
        // 1 is what `draw` draws; out of range is clamped, nonsense is 1.
        let mut scene = Scene::new(Size::new(100.0, 100.0));
        s.draw(&mut scene);
        let drawn = squares(&scene)[0];
        assert_eq!(at(&s, 1.0), drawn);
        assert_eq!(at(&s, 7.0), drawn);
        assert_eq!(at(&s, f64::NAN), drawn);
        assert_eq!(at(&s, -3.0), at(&s, 0.0));
        // Drawing changed nothing: the particles are what they were, and
        // the system carries on as one never drawn.
        assert_eq!(s.particles(), &held[..]);
        let mut fresh = ParticleSystem::new(s.emitter.clone(), 4).at(Point::new(10.0, 10.0));
        fresh.burst(1);
        fresh.step(0.25);
        fresh.step(0.25);
        fresh.step(0.25);
        s.step(0.25);
        assert_eq!(s.particles(), fresh.particles());
    }

    #[test]
    fn interpolation_takes_a_particle_back_no_further_than_its_birth() {
        // 4 in one step of a second, moving right at 100 a second: born at
        // 0.25, 0.5, 0.75 and 1.0 into it, so 75, 50, 25 and 0 along.
        let e = ParticleEmitter::new()
            .rate(4.0)
            .lifetime(10.0, 10.0)
            .speed(100.0, 100.0);
        let mut s = ParticleSystem::new(e, 16);
        s.step(1.0);
        let xs = |alpha: f64| {
            let mut scene = Scene::new(Size::new(100.0, 100.0));
            s.draw_interpolated(&mut scene, alpha);
            let xs: Vec<f64> = squares(&scene).iter().map(|q| q.0).collect();
            xs
        };
        assert_eq!(xs(1.0), [75.0, 50.0, 25.0, 0.0]);
        assert_eq!(xs(0.75), [50.0, 25.0, 0.0, 0.0]);
        assert_eq!(xs(0.5), [25.0, 0.0, 0.0, 0.0]);
        assert_eq!(xs(0.0), [0.0, 0.0, 0.0, 0.0]);
        // Rotation is taken back with the rest: a sprite spinning a
        // quarter turn a step is an eighth short half way through it.
        let image = Arc::new(Pixmap::from_rgba8(PhysicalSize::new(2, 2), vec![255; 16]));
        let sheet = SpriteSheet::grid(image, 2, 2);
        let e = ParticleEmitter::new()
            .lifetime(10.0, 10.0)
            .spin(FRAC_PI_2, FRAC_PI_2)
            .sprite(&sheet, [0]);
        let mut s = ParticleSystem::new(e, 2).at(Point::new(8.0, 8.0));
        s.burst(1);
        s.step(1.0);
        s.step(1.0);
        let mut back = s.clone();
        back.particles[0].rotation -= FRAC_PI_2 / 2.0;
        let (mut a, mut b) = (
            Scene::new(Size::new(16.0, 16.0)),
            Scene::new(Size::new(16.0, 16.0)),
        );
        s.draw_interpolated(&mut a, 0.5);
        back.draw(&mut b);
        assert_eq!(format!("{:?}", a.commands()), format!("{:?}", b.commands()));
    }

    /// A frame's GPU draw calls and state changes, in order, as the GPU
    /// renderers' lowering and batching make them: `"8 quads"` for a draw
    /// call of that many boxes and textured quads, `"Add"` for a change of
    /// blend mode, `"path"` for a path's stencil-and-cover.
    #[cfg(feature = "gpu")]
    fn gpu_calls(scene: &Scene) -> Vec<String> {
        use crate::gpu::batch::{Cmd, QUAD_VERTICES};
        use crate::gpu::ops::{self, Op, RasterCache};
        let size = scene.logical_size();
        let physical = PhysicalSize::new(size.width as u32, size.height as u32);
        let plan = ops::plan(scene, Color::BLACK, physical, &mut RasterCache::default());
        plan.cmds
            .iter()
            .map(|c| match c {
                Cmd::Quads(q) => format!("{} quads", q.count as usize / QUAD_VERTICES),
                Cmd::Op(i) => match &plan.ops[*i] {
                    Op::Blend(mode) => format!("{mode:?}"),
                    Op::Path { .. } => "path".into(),
                    other => panic!("{other:?}"),
                },
            })
            .collect()
    }

    /// A 64×64 sheet of sixteen 16×16 frames, white.
    #[cfg(feature = "gpu")]
    fn white_sheet() -> SpriteSheet {
        let image = Pixmap::from_rgba8(PhysicalSize::new(64, 64), vec![255; 64 * 64 * 4]);
        SpriteSheet::grid(Arc::new(image), 16, 16)
    }

    /// 200 particles of `e` spread over a 400×300 frame, half a second old.
    #[cfg(feature = "gpu")]
    fn spread(e: ParticleEmitter) -> ParticleSystem {
        let e = e
            .lifetime(2.0, 4.0)
            .speed(0.0, 20.0)
            .direction(0.0, TAU)
            .size(12.0, 6.0)
            .shape(EmitShape::Rect(Size::new(360.0, 260.0)));
        let mut s = ParticleSystem::new(e, 200).at(Point::new(200.0, 150.0));
        s.burst(200);
        s.prewarm(0.5, DT);
        s
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn a_blended_system_is_one_draw_call_between_two_state_changes() {
        let sheet = white_sheet();
        let sprites = ParticleEmitter::new()
            .rotation(0.0, TAU)
            .spin(-2.0, 2.0)
            .fade(Color::WHITE, Color::rgba(255, 160, 80, 120))
            .sprite(&sheet, 0..16);
        let frame = |e: ParticleEmitter| {
            let mut scene = Scene::new(Size::new(400.0, 300.0));
            scene.fill_rect(
                Rect::from_xywh(0.0, 0.0, 400.0, 300.0),
                Color::rgb(20, 30, 40),
            );
            assert_eq!(spread(e).draw(&mut scene), 200);
            gpu_calls(&scene)
        };
        // Source-over: the particles join the background's draw call.
        assert_eq!(frame(sprites.clone()), ["201 quads"]);
        // Additive: still one draw call for the 200, and the mode set
        // before it and set back after it, once each.
        assert_eq!(
            frame(sprites.additive()),
            ["1 quads", "Add", "200 quads", "Normal"]
        );
    }

    /// What the other looks cost on a GPU: upright squares and discs are
    /// boxes, which join any run of quads; turned squares sample the white
    /// texel, so they are one call but can't share one with a sheet's.
    #[cfg(feature = "gpu")]
    #[test]
    fn squares_and_discs_batch_and_join_a_sheet_s_draw_call() {
        let sheet = white_sheet();
        let squares = ParticleEmitter::new().color(Color::rgb(200, 120, 40));
        let turned = squares.clone().rotation(0.1, TAU).spin(-2.0, 2.0);
        let discs = squares.clone().circles();
        let sprites = ParticleEmitter::new().sprite(&sheet, 0..16);
        let frame = |emitters: &[&ParticleEmitter]| {
            let mut scene = Scene::new(Size::new(400.0, 300.0));
            for (i, e) in emitters.iter().enumerate() {
                let s = spread((*e).clone()).seed(i as u64);
                assert_eq!(s.draw(&mut scene), 200);
            }
            gpu_calls(&scene)
        };
        // Each look alone: one draw call for the 200.
        for e in [&squares, &turned, &discs, &sprites] {
            assert_eq!(frame(&[e]), ["200 quads"]);
        }
        // Squares, discs and sprites of one sheet, in any order: one call.
        assert_eq!(frame(&[&squares, &discs, &sprites]), ["600 quads"]);
        assert_eq!(frame(&[&sprites, &discs, &squares]), ["600 quads"]);
        assert_eq!(
            frame(&[&squares, &sprites, &discs, &sprites]),
            ["800 quads"]
        );
        // Turned squares are textured (the white texel): they take boxes
        // into their call, but a sheet's sprites are another texture.
        assert_eq!(frame(&[&squares, &turned, &discs]), ["600 quads"]);
        assert_eq!(frame(&[&turned, &sprites]), ["200 quads", "200 quads"]);
        assert_eq!(
            frame(&[&sprites, &turned, &sprites]),
            ["200 quads", "200 quads", "200 quads"]
        );
        // Sprites sampled nearest and linear from one sheet don't share one.
        let hard = sprites.clone().pixel_art();
        assert_eq!(frame(&[&sprites, &hard]), ["200 quads", "200 quads"]);
        // A blend mode is the system's own call between two state changes;
        // two systems in a row in one mode share them, and the call.
        let glow = discs.clone().additive();
        assert_eq!(
            frame(&[&squares, &glow, &sprites]),
            ["200 quads", "Add", "200 quads", "Normal", "200 quads"]
        );
        assert_eq!(frame(&[&glow, &glow]), ["Add", "400 quads", "Normal"]);
        // With something drawn between them, each has its own.
        assert_eq!(
            frame(&[&glow, &squares, &glow]),
            [
                "Add",
                "200 quads",
                "Normal",
                "200 quads",
                "Add",
                "200 quads",
                "Normal"
            ]
        );
    }
}
