// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The audio engine, kept where every system of the game can reach it.

use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;

use arioso::{AudioEngine, BusId, EventId, ParameterId, Position, VoiceId, VoicePosition};
use bevy::prelude::*;

use crate::ended::StartedSounds;

/// What plays the sound of the engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Output {
    /// The default output device of the system.
    /// The engine also runs when there is no device, and it takes a device when one appears.
    #[default]
    Device,
    /// Nothing.
    /// The engine mixes no sound at all.
    /// This is for a program with no sound, for example a game server.
    Nothing,
    /// The program itself, at this sample rate.
    /// The program asks the engine for the sound with `render`.
    /// This is for a test, or to write the sound of a game to a file.
    Offline(u32),
}

/// Says whether a tool outside the game, like `arioso-studio`, can watch the engine while the game runs.
/// Give this only to the builds for the people who make the game.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StudioLink {
    /// No tool can watch the engine.
    #[default]
    Off,
    /// A tool can watch the engine at this address, and cannot change anything.
    Watch(String),
    /// A tool can watch the engine at this address, and can also tune the game.
    /// The tool can change the gain of a bus, whether a bus is on pause, the settings of an effect and the value of a parameter.
    Tune(String),
}

impl StudioLink {
    /// A tool on the same machine can watch the engine, at the address that the tools use by default.
    pub fn watch() -> Self {
        Self::Watch(arioso::DEFAULT_PROFILE_ADDRESS.to_owned())
    }

    /// A tool on the same machine can watch the engine and tune the game, at the address that the tools use by default.
    pub fn tune() -> Self {
        Self::Tune(arioso::DEFAULT_PROFILE_ADDRESS.to_owned())
    }
}

/// The audio engine of the game.
/// The plugin makes this resource, and every function of [`AudioEngine`] can be called on it.
///
/// The resource adds a few functions that use the names that the sound banks give to the events and to the parameters.
#[derive(Resource)]
pub struct SoundEngine {
    /// The engine is shared with the tasks that give it the sound banks, away from the main thread.
    engine: Arc<AudioEngine>,
    /// The address where a tool outside the game reaches the engine, if a tool can.
    studio: Option<SocketAddr>,
    /// The sounds that were started with a name, to tell the game when they end.
    started: StartedSounds,
}

impl Deref for SoundEngine {
    type Target = AudioEngine;

    fn deref(&self) -> &AudioEngine {
        &self.engine
    }
}

impl SoundEngine {
    /// Makes the engine that plays to `output`.
    pub(crate) fn new(output: Output) -> Self {
        let engine = match output {
            Output::Device => AudioEngine::new(),
            Output::Nothing => AudioEngine::without_output(),
            Output::Offline(sample_rate) => AudioEngine::offline(sample_rate),
        };
        Self {
            engine: Arc::new(engine),
            studio: None,
            started: StartedSounds::default(),
        }
    }

    /// Lets a tool outside the game reach the engine, as `link` says.
    /// The result is written to the log.
    pub(crate) fn serve(&mut self, link: &StudioLink) {
        let (served, address, what) = match link {
            StudioLink::Off => return,
            StudioLink::Watch(address) => (self.serve_profile(address), address, "watched"),
            StudioLink::Tune(address) => (self.serve_tuning(address), address, "watched and tuned"),
        };
        match served {
            Ok(at) => {
                info!("the audio engine can be {what} at {at}");
                self.studio = Some(at);
            }
            Err(error) => error!("the audio engine cannot be {what} at {address}: {error}"),
        }
    }

    /// The engine, for a task that works away from the main thread.
    pub(crate) fn shared(&self) -> Arc<AudioEngine> {
        Arc::clone(&self.engine)
    }

    /// The sounds that were started with a name.
    pub(crate) fn started(&self) -> &StartedSounds {
        &self.started
    }

    /// Starts a sound with `start`, and writes down its name and its entity for the message that says its end.
    pub(crate) fn start(
        &self,
        event: &str,
        entity: Option<Entity>,
        start: impl FnOnce() -> VoiceId,
    ) -> VoiceId {
        let plays = |voice| self.is_voice_active(voice);
        let chosen = |voice| {
            let sound = self.voice_sound(voice)?;
            self.event_sound_name(self.find_event(event)?, sound)
        };
        self.started.start(event, entity, plays, chosen, start)
    }

    /// Returns the name of the sound that an event chose for this voice, as the bank gives it.
    /// The voice is what [`SoundEngine::play`] or [`SoundEngine::play_at`] gave back.
    ///
    /// An event with several sounds chooses one of them each time it is played.
    /// With the name of this sound, a game shows the text of the line that is said:
    ///
    /// ```
    /// # use bevy::prelude::*;
    /// # use bevy_arioso::SoundEngine;
    /// fn greet(engine: Res<SoundEngine>) {
    ///     let said = engine.play("greeting").and_then(|voice| engine.sound_name(voice));
    ///     match said.as_deref() {
    ///         Some("hello") => info!("Hello!"),
    ///         Some("good_morning") => info!("Good morning!"),
    ///         _ => {}
    ///     }
    /// }
    /// ```
    ///
    /// Returns nothing for a sound that has ended (see [`SoundEnded::sound`](crate::SoundEnded::sound)), that never played, or that the game started with a function of [`AudioEngine`] that takes no name.
    pub fn sound_name(&self, voice: VoiceId) -> Option<String> {
        self.started.sound(voice)
    }

    /// Returns the address where a tool outside the game reaches the engine.
    /// Returns nothing if no tool can reach the engine (see [`StudioLink`]).
    pub fn studio_address(&self) -> Option<SocketAddr> {
        self.studio
    }

    /// Plays the event with this name, with no place: the sound is the same in both ears.
    ///
    /// With the voice that this function gives back, a game can ask how far the sound has come ([`AudioEngine::voice_progress`]), and make it go on from another place ([`AudioEngine::seek`]).
    /// Returns nothing if no loaded bank has an event with this name.
    pub fn play(&self, event: &str) -> Option<VoiceId> {
        self.play_from(event, VoicePosition::Fixed)
    }

    /// Plays the event with this name at a place in the world.
    /// The sound stays at this place.
    /// Returns nothing if no loaded bank has an event with this name.
    pub fn play_at(&self, event: &str, place: Vec3) -> Option<VoiceId> {
        self.play_from(event, VoicePosition::Spatial(position(place)))
    }

    fn play_from(&self, event: &str, from: VoicePosition) -> Option<VoiceId> {
        let found: EventId = self.find_event(event)?;
        Some(self.start(event, None, || self.post_event(found, from)))
    }

    /// Gives a value to the parameter with this name, for the whole game.
    /// Returns `false` if no loaded bank has a parameter with this name.
    pub fn set_parameter_named(&self, parameter: &str, value: f32) -> bool {
        let found: Option<ParameterId> = self.find_parameter(parameter);
        if let Some(parameter) = found {
            self.set_parameter(parameter, value);
        }
        found.is_some()
    }

    /// Puts the bus with this name on pause, or lets it go on (see [`AudioEngine::set_bus_paused`]).
    /// On pause, everything that plays into the bus waits, and continues later from the same place.
    /// Returns `false` if no loaded bank has a bus with this name.
    ///
    /// This is for a pause that the game decides by hand.
    /// To follow the game clock of Bevy, see [`SoundPause`](crate::SoundPause).
    pub fn set_bus_paused_named(&self, bus: &str, paused: bool) -> bool {
        let found: Option<BusId> = self.find_bus(bus);
        if let Some(bus) = found {
            self.set_bus_paused(bus, paused);
        }
        found.is_some()
    }
}

/// A place of Bevy, as the engine takes it.
pub(crate) fn position(place: Vec3) -> Position {
    Position::new(f64::from(place.x), f64::from(place.y), f64::from(place.z))
}
