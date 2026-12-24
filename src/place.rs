// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The listener and the emitters: the entities of the game that hear sound and that make sound.
//! At every frame, the plugin tells the audio engine where these entities are and how fast they move.

use arioso::{DEFAULT_SPEED_OF_SOUND, Direction, EmitterId, Listener, Velocity};
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::prelude::*;

use crate::engine::{SoundEngine, position};

/// The entity that hears the sound of the game.
/// Usually this is the camera, or the character that the player controls.
///
/// The listener faces the direction that the entity faces (`-Z` of the entity), and the top of its head is the top of the entity (`+Y`).
/// Only one entity is the listener.
/// If several entities have this component, the plugin uses one of them and says so in the log.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component, Default, Debug, Clone, PartialEq)]
#[type_path = "bevy_arioso"]
#[require(Transform)]
pub struct SoundListener;

/// An entity that makes sound: a vehicle, a creature, a door.
/// Every event that is played on the entity is heard from the place of the entity, and it follows the entity.
///
/// The entity also has its own values for the parameters (see [`SetSoundParameter`](crate::SetSoundParameter)).
/// So each vehicle has its own motor speed.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component, Default, Debug, Clone, PartialEq)]
#[type_path = "bevy_arioso"]
#[require(Transform, EmitterLink)]
#[component(on_remove = let_go)]
pub struct SoundEmitter {
    /// How much the entity is hidden from the listener, for example behind a wall.
    /// The value goes from 0 (not hidden) to 1 (completely hidden).
    /// The sound is quieter and has fewer high frequencies.
    pub occlusion: f32,
    /// How much an object in the same room is between the entity and the listener.
    /// The value goes from 0 (nothing between them) to 1.
    /// Only the direct sound is reduced, and not the sound that goes to other buses.
    pub obstruction: f32,
    /// Says whether the sounds of the entity stop when this component is removed, or when the entity is despawned.
    /// When this is `false`, the sounds continue at the last place of the entity until they end.
    /// A looping sound never ends, so keep this `true` for an entity that plays a looping sound.
    pub stops_when_removed: bool,
}

impl Default for SoundEmitter {
    fn default() -> Self {
        Self {
            occlusion: 0.0,
            obstruction: 0.0,
            stops_when_removed: true,
        }
    }
}

/// The velocity of a listener or of an emitter, in units of the world per second.
/// The audio engine uses it for the Doppler effect.
///
/// Without this component, the plugin computes the velocity from the movement of the entity, in the way that [`SoundMotion`] says.
/// Give this component when the game knows the velocity better, for example from a physics engine.
/// Give a velocity of zero to an entity that jumps a short way from one place to another place, so that the jump is not heard as a fast movement.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component, Default, Debug, Clone, PartialEq)]
#[type_path = "bevy_arioso"]
pub struct SoundVelocity(pub Vec3);

/// How the plugin computes the velocity of a listener or of an emitter from its movement, when the game does not give a [`SoundVelocity`].
///
/// The plugin does not use the movement of one frame as it is, for two reasons.
/// The first reason is a thing that the game moves in `FixedUpdate`, and not at every frame.
/// Such a thing stays where it is for some frames, and then moves all at once.
/// Its movement from one frame to the next is nothing, and then much too fast, and the sound would go up and down with it.
/// So the plugin smooths the velocity over a short time.
/// The second reason is a thing that the game puts at another place all at once: a player that starts again, a camera that cuts to another view, a thing that is used again.
/// Such a jump is not a movement, so the plugin gives it no velocity.
///
/// ```
/// # use bevy::prelude::*;
/// # use bevy_arioso::{AriosoPlugin, Output, SoundMotion};
/// // A game where one unit is one centimetre: sound travels 34 300 units in one second.
/// App::new().add_plugins(AriosoPlugin {
///     output: Output::Offline(48_000),
///     motion: SoundMotion {
///         fastest: 34_300.0,
///         ..default()
///     },
///     ..default()
/// });
/// ```
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct SoundMotion {
    /// The time over which the velocity is smoothed, in seconds.
    /// A velocity that changes takes about this time to be heard in full.
    /// With 0, the velocity is the movement of the last frame, as it is.
    /// A good value is a few times the time between two steps of `FixedUpdate`.
    pub over: f32,
    /// The fastest that a thing moves, in units of the world per second.
    /// A thing that went further in one frame than this speed allows in the time of `over` has jumped: it gets a velocity of zero, and starts again from its new place.
    /// This is the speed of sound of the engine when it starts, 343, which is right for a world in metres.
    /// A game that uses another unit, or that changes the speed of sound of the engine, changes this value too.
    /// A game with things that really move faster than sound gives these things a [`SoundVelocity`].
    pub fastest: f32,
}

impl Default for SoundMotion {
    fn default() -> Self {
        Self {
            over: 0.1,
            fastest: DEFAULT_SPEED_OF_SOUND,
        }
    }
}

/// A velocity that is this slow, in units per second, is a velocity of zero.
/// So a thing that has stopped is told to the engine as a thing that does not move, and not as a thing that moves less and less for ever.
const STILL: f32 = 1.0e-4;

/// What the plugin keeps about a thing to compute how fast the thing moves.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Moving {
    /// The place where the thing was one frame ago.
    place: Option<Vec3>,
    /// The velocity after it was smoothed one time, and after it was smoothed a second time.
    /// One time is not enough: the steps of a thing that moves in `FixedUpdate` would still be heard a little.
    once: Vec3,
    twice: Vec3,
}

impl Moving {
    /// A thing that is at `place` and does not move.
    fn at(place: Vec3) -> Self {
        Self {
            place: Some(place),
            ..Self::default()
        }
    }

    /// Takes the place where the thing is now, `seconds` after the place before, and returns the velocity of the thing.
    /// The velocity is zero when the thing has no earlier place, when no time has passed, and when the thing has jumped.
    fn step(&mut self, place: Vec3, seconds: f32, motion: &SoundMotion) -> Vec3 {
        let before = self.place.replace(place);
        let (Some(before), true) = (before, seconds > 0.0) else {
            *self = Self::at(place);
            return Vec3::ZERO;
        };
        let gone = place - before;
        // (A time that is not a number, or that is below zero, is no time for the two lines that use it.)
        let over = motion.over;
        // The furthest that a thing goes in one frame without a jump.
        // A thing that moves in `FixedUpdate` makes in one frame the movement of a whole step, so one frame alone is too short a time to judge it.
        if gone.length() > motion.fastest * over.max(seconds) {
            *self = Self::at(place);
            return Vec3::ZERO;
        }
        let raw = gone / seconds;
        // How much of the way to the new value each smoothing goes in this frame.
        // Each of the two takes half of the time.
        let part = if over > 0.0 {
            1.0 - (-seconds / (over * 0.5)).exp()
        } else {
            1.0
        };
        self.once += (raw - self.once) * part;
        self.twice += (self.once - self.twice) * part;
        if self.twice.length() < STILL && raw == Vec3::ZERO {
            self.once = Vec3::ZERO;
            self.twice = Vec3::ZERO;
        }
        self.twice
    }
}

/// The emitter that the audio engine has for an entity.
/// The plugin adds this component and keeps it up to date.
/// Do not remove it by hand.
///
/// This component is not reflected, because it holds what the engine knows about the entity while the game runs.
/// An editor has nothing to change in it.
#[derive(Component, Debug, Clone, Copy, Default)]
#[component(on_remove = let_go)]
pub struct EmitterLink {
    id: Option<EmitterId>,
    /// What the engine was last told about the emitter.
    told: Told,
    /// What the plugin keeps to compute the velocity of the emitter.
    moving: Moving,
}

/// What the plugin last told the engine about an emitter.
/// The plugin tells the engine only what has changed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Told {
    place: Option<Vec3>,
    velocity: Vec3,
    occlusion: f32,
    obstruction: f32,
}

impl EmitterLink {
    /// Returns the emitter of the entity in the audio engine.
    /// Returns nothing until the plugin has made the emitter, at the end of the frame in which the entity got its [`SoundEmitter`].
    pub fn id(&self) -> Option<EmitterId> {
        self.id
    }
}

/// Removes from the audio engine the emitter of an entity that is no longer an emitter.
fn let_go(mut world: DeferredWorld, context: HookContext) {
    let entity = context.entity;
    let stops = world
        .get::<SoundEmitter>(entity)
        .is_none_or(|emitter| emitter.stops_when_removed);
    let id = match world.get_mut::<EmitterLink>(entity) {
        Some(mut link) => {
            link.told = Told::default();
            link.moving = Moving::default();
            link.id.take()
        }
        None => None,
    };
    let (Some(id), Some(engine)) = (id, world.get_resource::<SoundEngine>()) else {
        return;
    };
    if stops {
        engine.stop_emitter(id);
    }
    engine.remove_emitter(id);
}

fn velocity(of: Vec3) -> Velocity {
    Velocity::new(of.x, of.y, of.z)
}

fn direction(of: Dir3) -> Direction {
    Direction::new(of.x, of.y, of.z)
}

/// Tells the audio engine where the listener is, how it is turned and how fast it moves.
pub(crate) fn follow_listener(
    engine: Res<SoundEngine>,
    time: Res<Time>,
    motion: Res<SoundMotion>,
    listeners: Query<(Entity, &GlobalTransform, Option<&SoundVelocity>), With<SoundListener>>,
    mut before: Local<Option<(Entity, Moving)>>,
    mut said: Local<bool>,
) {
    // With several listeners, the plugin always uses the same one.
    let Some((entity, transform, given)) = listeners.iter().min_by_key(|(entity, ..)| *entity)
    else {
        *before = None;
        return;
    };
    if listeners.iter().len() > 1 && !*said {
        warn!("several entities have a SoundListener: only {entity} is the listener");
        *said = true;
    }
    let place = transform.translation();
    // The movement counts only if the listener is the same entity as one frame ago.
    let mut kept = before
        .and_then(|(was, kept)| (was == entity).then_some(kept))
        .unwrap_or_default();
    let moving = match given {
        Some(given) => {
            kept = Moving::at(place);
            given.0
        }
        None => kept.step(place, time.delta_secs(), &motion),
    };
    *before = Some((entity, kept));
    engine.set_listener(Listener {
        position: position(place),
        forward: direction(transform.forward()),
        up: direction(transform.up()),
        velocity: velocity(moving),
    });
}

/// Makes an emitter in the audio engine for each new [`SoundEmitter`], and tells the engine what changed for the other emitters.
pub(crate) fn follow_emitters(
    engine: Res<SoundEngine>,
    time: Res<Time>,
    motion: Res<SoundMotion>,
    mut emitters: Query<(
        &GlobalTransform,
        &SoundEmitter,
        &mut EmitterLink,
        Option<&SoundVelocity>,
    )>,
) {
    let seconds = time.delta_secs();
    for (transform, emitter, mut link, given) in &mut emitters {
        // The link changes at every frame, and nobody has to see that as a change of the entity.
        let link = link.bypass_change_detection();
        let place = transform.translation();
        let now = Told {
            place: Some(place),
            velocity: match given {
                // When the game stops giving the velocity, the plugin starts again from a thing that does not move.
                Some(given) => {
                    link.moving = Moving::at(place);
                    given.0
                }
                None => link.moving.step(place, seconds, &motion),
            },
            occlusion: emitter.occlusion,
            obstruction: emitter.obstruction,
        };
        let (id, told) = match link.id {
            Some(id) => (id, link.told),
            None => {
                let id = engine.create_emitter(position(place));
                link.id = Some(id);
                // A new emitter of the engine is at its place, does not move and is not hidden.
                let new = Told {
                    place: Some(place),
                    ..Told::default()
                };
                (id, new)
            }
        };
        if now.place != told.place {
            engine.set_emitter_position(id, position(place));
        }
        if now.velocity != told.velocity {
            engine.set_emitter_velocity(id, velocity(now.velocity));
        }
        if now.occlusion != told.occlusion {
            engine.set_emitter_occlusion(id, now.occlusion);
        }
        if now.obstruction != told.obstruction {
            engine.set_emitter_obstruction(id, now.obstruction);
        }
        link.told = now;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::{AriosoPlugin, Output};

    /// An application with the plugin and no output device, where each frame lasts a fiftieth of a second.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AriosoPlugin {
                output: Output::Offline(48_000),
                ..default()
            },
        ));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            20,
        )));
        app
    }

    fn told(app: &App, entity: Entity) -> Told {
        app.world().get::<EmitterLink>(entity).unwrap().told
    }

    /// Moves a thing along x at `speed`, for `seconds`, in an application that shows `frames` frames each second.
    /// The thing moves at every frame, or `steps` times each second when `steps` is given, as a thing that the game moves in `FixedUpdate` does.
    /// Returns the lowest and the highest velocity along x that the plugin computed during the second half of that time.
    fn moved(
        moving: &mut Moving,
        place: &mut Vec3,
        (speed, seconds): (f32, f32),
        (frames, steps): (f32, Option<f32>),
        motion: &SoundMotion,
    ) -> (f32, f32) {
        let (mut lowest, mut highest) = (f32::INFINITY, f32::NEG_INFINITY);
        let count = (seconds * frames).round() as usize;
        // The time since the last step of the thing.
        let mut waited = 0.0;
        for frame in 0..count {
            match steps {
                Some(steps) => {
                    waited += 1.0 / frames;
                    while waited >= 1.0 / steps {
                        waited -= 1.0 / steps;
                        place.x += speed / steps;
                    }
                }
                None => place.x += speed / frames,
            }
            let velocity = moving.step(*place, 1.0 / frames, motion);
            assert_eq!((velocity.y, velocity.z), (0.0, 0.0));
            if frame >= count / 2 {
                lowest = lowest.min(velocity.x);
                highest = highest.max(velocity.x);
            }
        }
        (lowest, highest)
    }

    #[test]
    fn a_velocity_is_smoothed_over_a_short_time() {
        let motion = SoundMotion::default();
        assert_eq!((motion.over, motion.fastest), (0.1, 343.0));
        let (mut moving, mut place) = (Moving::default(), Vec3::new(5.0, 2.0, -1.0));
        // A thing with no earlier place does not move.
        assert_eq!(moving.step(place, 0.01, &motion), Vec3::ZERO);
        // The thing starts to move at 30 units per second.
        // After one frame, the plugin gives a small part of this velocity.
        let (first, _) = moved(
            &mut moving,
            &mut place,
            (30.0, 0.01),
            (100.0, None),
            &motion,
        );
        assert!(first > 0.0 && first < 3.0, "{first}");
        // After a tenth of a second, the plugin gives more than half of it, and after one second all of it.
        let (_, tenth) = moved(
            &mut moving,
            &mut place,
            (30.0, 0.09),
            (100.0, None),
            &motion,
        );
        assert!(tenth > 15.0 && tenth < 27.0, "{tenth}");
        let (lowest, highest) = moved(&mut moving, &mut place, (30.0, 1.0), (100.0, None), &motion);
        assert!(lowest > 29.99 && highest < 30.01, "{lowest} {highest}");
        // The thing stops: the velocity goes down, and then it is exactly zero.
        let after = moving.step(place, 0.01, &motion).x;
        assert!(after > 20.0 && after < 30.0, "{after}");
        let (lowest, highest) = moved(&mut moving, &mut place, (0.0, 2.0), (100.0, None), &motion);
        assert_eq!((lowest, highest), (0.0, 0.0));
        assert_eq!(moving, Moving::at(place));

        // With no time to smooth over, the velocity is the movement of the last frame.
        let raw = SoundMotion {
            over: 0.0,
            ..motion
        };
        let mut moving = Moving::at(Vec3::ZERO);
        assert_eq!(
            moving.step(Vec3::new(0.5, 0.0, -1.0), 0.5, &raw),
            Vec3::new(1.0, 0.0, -2.0)
        );
        assert_eq!(
            moving.step(Vec3::new(0.5, 0.0, -1.0), 0.5, &raw),
            Vec3::ZERO
        );
        // A time that is not a number, or that is below zero, is no time.
        for over in [f32::NAN, -1.0, f32::NEG_INFINITY] {
            let odd = SoundMotion { over, ..motion };
            let mut moving = Moving::at(Vec3::ZERO);
            assert_eq!(moving.step(Vec3::X, 0.5, &odd), Vec3::X * 2.0, "{over}");
        }
    }

    #[test]
    fn a_thing_that_moves_by_steps_is_heard_as_a_thing_that_moves_evenly() {
        // The game shows 144 frames each second, and moves the thing 64 times each second, at 30 units per second.
        let shown = (144.0, Some(64.0));
        // The movement of one frame alone is nothing, or much too fast.
        let raw = SoundMotion {
            over: 0.0,
            ..default()
        };
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        let (lowest, highest) = moved(&mut moving, &mut place, (30.0, 2.0), shown, &raw);
        assert!(lowest == 0.0 && highest > 60.0, "{lowest} {highest}");
        // Smoothed, the velocity stays within two parts in a hundred of the true velocity.
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        let smooth = SoundMotion::default();
        let (lowest, highest) = moved(&mut moving, &mut place, (30.0, 2.0), shown, &smooth);
        assert!(lowest > 29.4 && highest < 30.6, "{lowest} {highest}");
        // For a thing that moves only 30 times each second, it stays within six parts in a hundred.
        // A game with such a thing can smooth over a longer time.
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        let slow = (144.0, Some(30.0));
        let (lowest, highest) = moved(&mut moving, &mut place, (30.0, 2.0), slow, &smooth);
        assert!(lowest > 28.2 && highest < 31.8, "{lowest} {highest}");
        let longer = SoundMotion {
            over: 0.3,
            ..default()
        };
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        let (lowest, highest) = moved(&mut moving, &mut place, (30.0, 4.0), slow, &longer);
        assert!(lowest > 29.7 && highest < 30.3, "{lowest} {highest}");
    }

    #[test]
    fn a_thing_that_jumps_does_not_move() {
        let motion = SoundMotion::default();
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        moved(&mut moving, &mut place, (30.0, 1.0), (100.0, None), &motion);
        // The fastest thing goes 34.3 units in the tenth of a second that the velocity is smoothed over.
        // A thing that goes further in one frame has jumped: it does not move, and it starts again from where it is.
        place.x += 35.0;
        assert_eq!(moving.step(place, 0.01, &motion), Vec3::ZERO);
        assert_eq!(moving, Moving::at(place));
        let (again, _) = moved(
            &mut moving,
            &mut place,
            (30.0, 0.01),
            (100.0, None),
            &motion,
        );
        assert!(again > 0.0 && again < 3.0, "{again}");
        // A shorter way in one frame is a movement.
        place.x += 34.0;
        assert!(moving.step(place, 0.01, &motion).x > 100.0);

        // A thing that moves fast in large steps does not jump at each step.
        // The thing moves at 300 units per second, 30 times each second, so each step is 10 units, in a frame of a 144th of a second.
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        let large = (144.0, Some(30.0));
        let (lowest, highest) = moved(&mut moving, &mut place, (300.0, 2.0), large, &motion);
        assert!(lowest > 280.0 && highest < 320.0, "{lowest} {highest}");

        // With no time to smooth over, a jump is judged on one frame: 4 units in a hundredth of a second is faster than sound.
        let raw = SoundMotion {
            over: 0.0,
            ..motion
        };
        let mut moving = Moving::at(Vec3::ZERO);
        assert_eq!(moving.step(Vec3::X * 3.0, 0.01, &raw), Vec3::X * 300.0);
        assert_eq!(moving.step(Vec3::X * 7.0, 0.01, &raw), Vec3::ZERO);
        // A game can say that nothing is too fast.
        let free = SoundMotion {
            fastest: f32::INFINITY,
            ..raw
        };
        let mut moving = Moving::at(Vec3::ZERO);
        assert_eq!(moving.step(Vec3::X * 1.0e6, 1.0, &free), Vec3::X * 1.0e6);
    }

    #[test]
    fn nothing_moves_when_no_time_has_passed() {
        let motion = SoundMotion::default();
        let (mut moving, mut place) = (Moving::at(Vec3::ZERO), Vec3::ZERO);
        moved(&mut moving, &mut place, (30.0, 1.0), (100.0, None), &motion);
        // The clock of the game is on pause, and something moves the thing.
        place.x += 2.0;
        assert_eq!(moving.step(place, 0.0, &motion), Vec3::ZERO);
        assert_eq!(moving, Moving::at(place));
        // When time passes again, the thing has not moved since then.
        assert_eq!(moving.step(place, 0.01, &motion), Vec3::ZERO);
    }

    #[test]
    fn the_engine_is_told_how_fast_an_emitter_moves() {
        let mut app = app();
        // First, the plugin uses the movement of each frame as it is.
        app.insert_resource(SoundMotion {
            over: 0.0,
            ..default()
        });
        let thing = app.world_mut().spawn(SoundEmitter::default()).id();
        // A new emitter does not move.
        app.update();
        assert!(
            app.world()
                .get::<EmitterLink>(thing)
                .unwrap()
                .id()
                .is_some()
        );
        assert_eq!(told(&app, thing).velocity, Vec3::ZERO);
        assert_eq!(told(&app, thing).place, Some(Vec3::ZERO));

        // Half a unit in a fiftieth of a second is 25 units per second.
        let step = Vec3::new(0.5, 0.0, 0.0);
        app.world_mut()
            .entity_mut(thing)
            .insert(Transform::from_translation(step));
        app.update();
        assert_eq!(told(&app, thing).place, Some(step));
        assert!((told(&app, thing).velocity - Vec3::new(25.0, 0.0, 0.0)).length() < 1e-3);

        // An emitter that stays where it is has stopped.
        app.update();
        assert_eq!(told(&app, thing).velocity, Vec3::ZERO);

        // The game can say the velocity itself, and then the movement does not count.
        let given = Vec3::new(0.0, 3.0, 0.0);
        app.world_mut().entity_mut(thing).insert((
            Transform::from_translation(step * 2.0),
            SoundVelocity(given),
        ));
        app.update();
        assert_eq!(told(&app, thing).velocity, given);
        // When the game no longer says the velocity, the emitter starts again as a thing that does not move.
        app.world_mut().entity_mut(thing).remove::<SoundVelocity>();
        app.update();
        assert_eq!(told(&app, thing).velocity, Vec3::ZERO);

        // The plugin of a game smooths the velocity, and knows a jump, unless the game says something else to the plugin.
        assert_eq!(AriosoPlugin::default().motion, SoundMotion::default());
        let other = SoundMotion {
            over: 0.25,
            fastest: 1000.0,
        };
        let mut with_other = App::new();
        with_other.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AriosoPlugin {
                output: Output::Offline(48_000),
                motion: other,
                ..default()
            },
        ));
        assert_eq!(*with_other.world().resource::<SoundMotion>(), other);
        app.insert_resource(SoundMotion::default());
        let mut place = step * 2.0;
        let mut frame = |app: &mut App, by: f32| {
            place.x += by;
            app.world_mut()
                .entity_mut(thing)
                .insert(Transform::from_translation(place));
            app.update();
            told(app, thing).velocity.x
        };
        let first = frame(&mut app, 0.5);
        assert!(first > 0.0 && first < 10.0, "{first}");
        let mut last = first;
        for _ in 0..50 {
            last = frame(&mut app, 0.5);
        }
        assert!((last - 25.0).abs() < 0.01, "{last}");
        assert_eq!(frame(&mut app, 500.0), 0.0);
    }

    #[test]
    fn the_engine_is_told_how_much_an_emitter_is_hidden() {
        let mut app = app();
        let hidden = SoundEmitter {
            occlusion: 0.4,
            obstruction: 0.7,
            ..default()
        };
        let thing = app.world_mut().spawn(hidden).id();
        app.update();
        assert_eq!(told(&app, thing).occlusion, 0.4);
        assert_eq!(told(&app, thing).obstruction, 0.7);
    }
}
