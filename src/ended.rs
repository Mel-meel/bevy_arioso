// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sounds that have ended, told to the game with the names that the game used.
//!
//! The engine only knows its own identifiers.
//! So the plugin writes down the name and the entity of each sound that it starts, and finds them again when the sound ends.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use arioso::{AudioEngine, EndReason, EndedVoice, MAX_ENDED_VOICES, VoiceId};
use bevy::prelude::*;

use crate::engine::SoundEngine;
use crate::place::EmitterLink;

/// A sound has ended, or it could not play at all.
///
/// The plugin sends this message one time for each sound that the engine started, at the end of the frame, so the game reads it in the next frame.
/// With it, a game says the next line of a dialogue after the line that has just ended:
///
/// ```
/// # use bevy::prelude::*;
/// # use bevy_arioso::{EndReason, PlaySoundEvent, SoundEnded};
/// fn answer(mut ended: MessageReader<SoundEnded>, mut sounds: MessageWriter<PlaySoundEvent>) {
///     for sound in ended.read() {
///         if sound.is("question") && sound.why == EndReason::Finished {
///             sounds.write(PlaySoundEvent::new("answer"));
///         }
///     }
/// }
/// ```
///
/// Look at [`why`](SoundEnded::why) before you play the same event again.
/// On an engine that plays nothing (see [`Output::Nothing`](crate::Output::Nothing)), each sound ends at once with [`EndReason::NotPlayed`], and the game would ask for it again at every frame.
///
/// A sound that loops ends only when it is stopped.
/// A [`PlaySoundEvent`](crate::PlaySoundEvent) with a name that no loaded bank has starts no sound, so no message comes for it.
/// The same is true for a sound that was stopped while it waited for its bank.
///
/// The engine gives each ended sound one time only, and the plugin takes them all.
/// So a game that uses this plugin reads this message, and does not call [`AudioEngine::ended_voices`](arioso::AudioEngine::ended_voices).
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct SoundEnded {
    /// The name of the event, as the game gave it.
    /// This is `None` for a sound that the game started with a function of [`AudioEngine`](arioso::AudioEngine) that takes no name, for example `post_event`.
    /// The game knows such a sound by its `voice`.
    pub event: Option<String>,
    /// The entity that the sound was played on, if there was one.
    /// This entity can be gone now.
    pub entity: Option<Entity>,
    /// The identifier of the sound in the engine.
    /// This is what [`SoundEngine::play`] gave back.
    pub voice: VoiceId,
    /// Why the sound ended.
    pub why: EndReason,
}

impl SoundEnded {
    /// Tells whether the sound was played by the event with this name.
    pub fn is(&self, event: &str) -> bool {
        self.event.as_deref() == Some(event)
    }
}

/// What the plugin writes down about a sound when the sound starts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Started {
    event: String,
    entity: Option<Entity>,
}

/// The sounds that were started with a name, and that have not ended yet.
#[derive(Debug, Default)]
pub(crate) struct StartedSounds(Mutex<HashMap<VoiceId, Started>>);

impl StartedSounds {
    /// If a system panics while it holds this list, the list stays usable, because nothing in it is ever left half-done.
    fn list(&self) -> MutexGuard<'_, HashMap<VoiceId, Started>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a sound with `start`, and writes it down.
    /// `plays` tells whether a sound still plays.
    ///
    /// The list is held from before the start of the sound.
    /// A sound that cannot play ends at once, and a system on another thread can ask for the ended sounds at that moment.
    /// This system then waits until the sound is written down.
    pub fn start(
        &self,
        event: &str,
        entity: Option<Entity>,
        plays: impl Fn(VoiceId) -> bool,
        start: impl FnOnce() -> VoiceId,
    ) -> VoiceId {
        let mut list = self.list();
        let voice = start();
        // The engine gives back every sound that ends, so the list stays short.
        // It grows only if the game takes the ended sounds from the engine itself: the plugin then never hears of them, and forgets them here.
        if list.len() >= MAX_ENDED_VOICES && list.len().is_power_of_two() {
            list.retain(|&voice, _| plays(voice));
        }
        let event = event.to_owned();
        list.insert(voice, Started { event, entity });
        voice
    }

    /// Takes the sounds that have ended from the engine, each one with what was written down about it, and forgets them.
    fn take_ended(&self, engine: &AudioEngine) -> Vec<(EndedVoice, Option<Started>)> {
        let mut list = self.list();
        let ended = engine.ended_voices().into_iter();
        ended
            .map(|ended| (ended, list.remove(&ended.voice)))
            .collect()
    }
}

/// Tells the game which sounds have ended.
pub(crate) fn tell_ended(
    engine: Res<SoundEngine>,
    emitters: Query<(Entity, &EmitterLink)>,
    mut messages: MessageWriter<SoundEnded>,
) {
    for (ended, started) in engine.started().take_ended(&engine) {
        let EndedVoice {
            voice,
            emitter,
            why,
            ..
        } = ended;
        let (event, entity) = match started {
            Some(started) => (Some(started.event), started.entity),
            // The game started this sound with a function of the engine itself.
            None => {
                let on = |emitter| emitters.iter().find(|(_, link)| link.id() == Some(emitter));
                (None, emitter.and_then(on).map(|(entity, _)| entity))
            }
        };
        messages.write(SoundEnded {
            event,
            entity,
            voice,
            why,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use arioso::{Event, VoicePosition};

    use super::*;

    #[test]
    fn the_list_of_started_sounds_does_not_grow_for_ever() {
        let engine = AudioEngine::without_output();
        let event = engine.create_event(Event::default());
        let started = StartedSounds::default();
        // Nobody tells the plugin that these sounds have ended.
        let post = || engine.post_event(event, VoicePosition::Fixed);
        let first = started.start("first", None, |_| true, post);
        for _ in 0..3 * MAX_ENDED_VOICES {
            started.start("lost", None, |voice| voice == first, post);
        }
        assert!(started.list().len() <= MAX_ENDED_VOICES);
        // A sound that still plays is not forgotten.
        assert_eq!(started.list().remove(&first).unwrap().event, "first");
    }

    #[test]
    fn a_sound_that_ends_at_once_has_its_name_whatever_the_threads_do() {
        let engine = AudioEngine::without_output();
        let event = engine.create_event(Event::default());
        let started = StartedSounds::default();
        let count = 20_000;
        // How many sounds were told as ended, and how many of them had no name.
        let (told, nameless) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|threads| {
            threads.spawn(|| {
                for sent in 0..count {
                    let post = || engine.post_event(event, VoicePosition::Fixed);
                    started.start("shot", None, |_| true, post);
                    // The engine keeps the last ended sounds only, so this thread does not go too far ahead.
                    while sent > told.load(Ordering::Relaxed) + 100 {
                        std::thread::yield_now();
                    }
                }
            });
            while told.load(Ordering::Relaxed) < count {
                for (_, started) in started.take_ended(&engine) {
                    if started.is_none_or(|started| started.event != "shot") {
                        nameless.fetch_add(1, Ordering::Relaxed);
                    }
                    told.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        assert_eq!(nameless.into_inner(), 0);
        assert!(started.list().is_empty());
    }
}
