// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A plugin that gives the [`arioso`] audio middleware to a game made with Bevy.
//!
//! The plugin does the work that a game would do by hand with the audio engine:
//!
//! - It makes the engine, and keeps it in a resource ([`SoundEngine`]).
//! - It loads sound banks as assets ([`SoundBank`]), and loads a bank again when its file changes.
//!   The engine takes each bank away from the main thread, so the game does not wait.
//! - It tells the engine where the listener is ([`SoundListener`]).
//! - It makes an emitter for each entity that makes sound, and moves the emitter with the entity ([`SoundEmitter`]).
//! - It gives the velocities to the engine, for the Doppler effect ([`SoundVelocity`], [`SoundMotion`]).
//! - It plays and stops events, and sets parameters, from messages that use names ([`PlaySoundEvent`], [`StopSoundEvent`], [`SetSoundParameter`]).
//!   The game chooses what happens to a message that comes before its bank is ready ([`EarlyMessages`]).
//! - It tells the game which sounds have started ([`SoundStarted`]), and which sounds have ended, and why ([`SoundEnded`]).
//! - It makes the sounds that the game chooses wait while the game clock of Bevy is on pause ([`SoundPause`]).
//! - It lets the `arioso-studio` tool watch and tune the game while the game runs ([`StudioLink`]).
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_arioso::prelude::*;
//!
//! fn main() {
//!     App::new()
//!         .add_plugins((DefaultPlugins, AriosoPlugin::default()))
//!         .add_systems(Startup, setup)
//!         .add_systems(Update, start_the_music)
//!         .run();
//! }
//!
//! /// Keeps the bank loaded: the bank stays in the engine for as long as this handle exists.
//! #[derive(Resource)]
//! struct GameSounds(Handle<SoundBank>);
//!
//! fn setup(mut commands: Commands, assets: Res<AssetServer>) {
//!     commands.insert_resource(GameSounds(assets.load("game.bank.ron")));
//!     // The camera hears the game.
//!     commands.spawn((Transform::default(), SoundListener));
//!     // A thing that makes sound, ten units in front of the camera.
//!     commands.spawn((Transform::from_xyz(0.0, 0.0, -10.0), SoundEmitter::default()));
//! }
//!
//! /// Plays the music when the bank is ready.
//! fn start_the_music(
//!     mut loaded: MessageReader<SoundBankLoaded>,
//!     mut sounds: MessageWriter<PlaySoundEvent>,
//! ) {
//!     for _ in loaded.read() {
//!         sounds.write(PlaySoundEvent::new("music"));
//!     }
//! }
//! ```
//!
//! This plugin does not use `bevy_audio`, and the two do not know about each other.
//! A game that uses this plugin for all its sound can turn the audio features of Bevy off.

mod bank;
mod ended;
mod engine;
mod messages;
mod pause;
mod place;

pub use arioso;
pub use arioso::EndReason;

pub use bank::{
    SoundBank, SoundBankError, SoundBankLoaded, SoundBankLoader, SoundBankRefused, SoundBanks,
};
pub use ended::{SoundEnded, SoundStarted};
pub use engine::{Output, SoundEngine, StudioLink};
pub use messages::{
    EarlyMessages, PlaySoundEvent, SetSoundParameter, SoundPlace, StopSoundEmitter, StopSoundEvent,
};
pub use pause::SoundPause;
pub use place::{EmitterLink, SoundEmitter, SoundListener, SoundMotion, SoundVelocity};

use bevy::asset::AssetEventSystems;
use bevy::prelude::*;
use bevy::transform::TransformSystems;

/// What a game usually needs from this crate.
pub mod prelude {
    pub use crate::{
        AriosoPlugin, AriosoSystems, EarlyMessages, EmitterLink, EndReason, Output, PlaySoundEvent,
        SetSoundParameter, SoundBank, SoundBankLoaded, SoundBankRefused, SoundBanks, SoundEmitter,
        SoundEnded, SoundEngine, SoundListener, SoundMotion, SoundPause, SoundPlace, SoundStarted,
        SoundVelocity, StopSoundEmitter, StopSoundEvent, StudioLink,
    };
}

/// Adds the `arioso` audio engine to an application.
///
/// Add this plugin after the plugins of Bevy.
/// Without the asset plugin of Bevy, the plugin still works, but it loads no sound bank from a file.
#[derive(Debug, Clone, Default)]
pub struct AriosoPlugin {
    /// Says what the plugin does with what the game asks for before the sound bank that has the name is in the engine.
    /// By default, the plugin loses it and says so in the log.
    /// The plugin keeps this value in a resource, and the game can change the resource later.
    pub early: EarlyMessages,
    /// Says how the plugin computes a velocity from the movement of a thing, for the Doppler effect.
    /// The plugin keeps this value in a resource, and the game can change the resource later.
    pub motion: SoundMotion,
    /// What plays the sound of the engine.
    /// By default, this is the output device of the system.
    pub output: Output,
    /// Says whether a tool outside the game can watch the engine and tune the game.
    /// By default, no tool can.
    pub studio: StudioLink,
    /// Says which sounds wait while the game clock of Bevy is on pause.
    /// By default, no sound waits.
    /// The plugin keeps this value in a resource, and the game can change the resource later.
    pub pause: SoundPause,
}

/// The steps of the plugin, in the order in which they run at the end of each frame.
/// All of them run in `PostUpdate`, after the transforms of the entities are computed.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AriosoSystems {
    /// The sound banks that were loaded, changed or removed are given to the engine.
    /// The engine takes a bank away from the main thread, so a bank is ready some frames later.
    Banks,
    /// The buses that wait with the game clock are put on pause, or go on (see [`SoundPause`]).
    Pause,
    /// The engine is told where the listener and the emitters are.
    Places,
    /// The messages of the game are given to the engine: first the parameters, then the stops, then the events to play.
    Messages,
    /// The game is told which sounds have started ([`SoundStarted`]), and which sounds have ended ([`SoundEnded`]).
    Ended,
}

impl Plugin for AriosoPlugin {
    fn build(&self, app: &mut App) {
        // The warnings of the engine go to the log of the game, with the other messages.
        arioso::set_warning_handler(|warning| warn!("{warning}"));
        let mut engine = SoundEngine::new(self.output);
        engine.serve(&self.studio);
        app.insert_resource(engine)
            .init_resource::<SoundBanks>()
            .insert_resource(self.pause.clone())
            .insert_resource(self.motion)
            .insert_resource(self.early)
            .init_resource::<messages::Kept>()
            // An editor finds these components by their type, and it can show and change their fields.
            .register_type::<SoundListener>()
            .register_type::<SoundEmitter>()
            .register_type::<SoundVelocity>()
            .add_message::<SoundBankLoaded>()
            .add_message::<SoundBankRefused>()
            .add_message::<PlaySoundEvent>()
            .add_message::<StopSoundEvent>()
            .add_message::<StopSoundEmitter>()
            .add_message::<SetSoundParameter>()
            .add_message::<SoundStarted>()
            .add_message::<SoundEnded>()
            .configure_sets(
                PostUpdate,
                (
                    AriosoSystems::Banks,
                    AriosoSystems::Pause,
                    AriosoSystems::Places,
                    AriosoSystems::Messages,
                    AriosoSystems::Ended,
                )
                    .chain()
                    .after(TransformSystems::Propagate),
            )
            .add_systems(
                PostUpdate,
                (
                    pause::follow_clock.in_set(AriosoSystems::Pause),
                    (place::follow_listener, place::follow_emitters).in_set(AriosoSystems::Places),
                    (
                        messages::set_parameters,
                        messages::stop_sounds,
                        messages::play_events,
                    )
                        .chain()
                        .in_set(AriosoSystems::Messages),
                    ended::tell_sounds.in_set(AriosoSystems::Ended),
                ),
            );
        if app.is_plugin_added::<AssetPlugin>() {
            app.init_asset::<SoundBank>()
                .init_asset_loader::<SoundBankLoader>()
                .add_systems(
                    PostUpdate,
                    bank::follow_banks
                        .in_set(AriosoSystems::Banks)
                        .after(AssetEventSystems),
                );
        } else {
            warn!("the asset plugin is not there: no sound bank is loaded from a file");
        }
    }
}
