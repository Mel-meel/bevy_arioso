// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pause of the game, given to the audio engine.
//! When the game clock of Bevy is on pause, the plugin puts on pause the buses that the game chose.

use std::collections::HashSet;

use arioso::BusId;
use bevy::prelude::*;

use crate::bank::SoundBanks;
use crate::engine::SoundEngine;

/// Says which sounds wait while the game clock of Bevy is on pause.
///
/// The game clock is `Time<Virtual>`: a game puts it on pause with `pause`, and lets it go on with `unpause`.
/// The plugin then puts buses of the audio engine on pause, and lets them go on with the clock.
/// A bus on pause stops with everything that plays into it: the sounds, the fades, the music that is decoded while it plays, and the tails of the effects.
/// All of it continues from the same place when the clock goes on (see [`AudioEngine::set_bus_paused`](arioso::AudioEngine::set_bus_paused)).
///
/// By default, the clock stops no sound.
/// Most games do not want every sound to stop: the menu of the pause still makes its sounds.
/// So a game usually has one bus for the sounds of its world, and names this bus here.
///
/// ```no_run
/// use bevy::prelude::*;
/// use bevy_arioso::prelude::*;
///
/// App::new()
///     .add_plugins((
///         DefaultPlugins,
///         AriosoPlugin {
///             // The bus "world" of a sound bank, and every bus that plays into it.
///             pause: SoundPause::buses(["world"]),
///             ..default()
///         },
///     ))
///     .add_message::<MenuKey>()
///     .add_systems(Update, open_or_close_the_menu)
///     .run();
///
/// /// The player pressed the key that opens the menu, or that closes it.
/// #[derive(Message)]
/// struct MenuKey;
///
/// fn open_or_close_the_menu(mut keys: MessageReader<MenuKey>, mut clock: ResMut<Time<Virtual>>) {
///     for _ in keys.read() {
///         // On pause, the sounds of the world wait with the game, and the sounds of the menu play on.
///         clock.toggle();
///     }
/// }
/// ```
///
/// This value is a resource, so the game can change it while it runs.
/// The plugin only lets go on the buses that it put on pause itself.
/// A game that puts a bus on pause by hand, with the engine, lets this bus go on by hand too, and does not name the same bus here.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub enum SoundPause {
    /// No sound waits: the clock of the game and the sound do not know about each other.
    #[default]
    Nothing,
    /// Every sound waits: the plugin puts the master bus on pause.
    Everything,
    /// The buses with these names wait, with everything that plays into them.
    /// The names are the names that the sound banks give to their buses.
    /// A bank can be loaded after the pause has started: its bus is put on pause as soon as the engine has the bank.
    Buses(Vec<String>),
}

impl SoundPause {
    /// The buses with these names wait while the game clock is on pause.
    pub fn buses<N: Into<String>>(names: impl IntoIterator<Item = N>) -> Self {
        Self::Buses(names.into_iter().map(Into::into).collect())
    }
}

/// What the plugin remembers about the pause from one frame to the next.
#[derive(Default)]
pub(crate) struct Held {
    /// The buses that the plugin put on pause, and that it has not let go on since.
    buses: Vec<BusId>,
    /// The names that no loaded bank has, and that the plugin has already said in the log.
    said: HashSet<String>,
}

/// Puts on pause the buses that wait with the game clock, when the clock is on pause, and lets them go on when the clock goes on.
pub(crate) fn follow_clock(
    engine: Res<SoundEngine>,
    pause: Res<SoundPause>,
    clock: Res<Time<Virtual>>,
    banks: Res<SoundBanks>,
    mut held: Local<Held>,
) {
    let paused = clock.is_paused();
    if !paused && held.buses.is_empty() {
        // This is the case of almost every frame, and it costs nothing.
        return;
    }
    // The buses that must be on pause now.
    // The names are looked up at every frame of a pause, because a bank can come, go or change during the pause.
    let mut wanted = Vec::new();
    if paused {
        match &*pause {
            SoundPause::Nothing => {}
            SoundPause::Everything => wanted.push(BusId::MASTER),
            SoundPause::Buses(names) => {
                for name in names {
                    match engine.find_bus(name) {
                        Some(bus) => wanted.push(bus),
                        // While the engine still takes banks, the bus can be in one of them.
                        None if banks.is_busy() => {}
                        None => {
                            if held.said.insert(name.clone()) {
                                warn!(
                                    "no loaded sound bank has a bus named \"{name}\": the game clock cannot put it on pause"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    for &bus in held.buses.iter().filter(|bus| !wanted.contains(bus)) {
        // The engine ignores a bus that no longer exists.
        engine.set_bus_paused(bus, false);
    }
    for &bus in wanted.iter().filter(|bus| !held.buses.contains(bus)) {
        engine.set_bus_paused(bus, true);
    }
    held.buses = wanted;
}
