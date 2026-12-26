// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sounds that have started and the sounds that have ended, told to the game with the names that the game used.
//!
//! The engine only knows its own identifiers.
//! So the plugin writes down the name and the entity of each sound that it starts, and finds them again when the sound ends.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

use arioso::{AudioEngine, EndReason, EndedVoice, MAX_ENDED_VOICES, VoiceId};
use bevy::prelude::*;

use crate::engine::SoundEngine;
use crate::place::EmitterLink;

/// A sound has started.
///
/// The plugin sends this message one time for each sound that it started by the name of its event, at the end of the frame, so the game reads it in the next frame.
/// These are the sounds of [`PlaySoundEvent`](crate::PlaySoundEvent), of [`SoundEngine::play`] and of [`SoundEngine::play_at`].
/// With it, a game shows the text of the line that is said, also when the event chooses one line among several:
///
/// ```
/// # use bevy::prelude::*;
/// # use bevy_arioso::SoundStarted;
/// fn show_the_text(mut started: MessageReader<SoundStarted>) {
///     for sound in started.read().filter(|sound| sound.is("greeting")) {
///         match sound.sound.as_deref() {
///             Some("hello") => info!("Hello!"),
///             Some("good_morning") => info!("Good morning!"),
///             _ => {}
///         }
///     }
/// }
/// ```
///
/// A [`SoundEnded`] with the same `voice` comes when the sound ends, and never in an earlier frame than this message.
/// A sound that cannot play at all sends only [`SoundEnded`], for example on an engine that plays nothing.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct SoundStarted {
    /// The name of the event, as the game gave it.
    pub event: String,
    /// The name of the sound that the event chose, as the bank gives it.
    /// This is `None` for a sound that comes from no bank.
    pub sound: Option<String>,
    /// The entity that the sound plays on, if there is one.
    pub entity: Option<Entity>,
    /// The identifier of the sound in the engine.
    /// With it, a game can follow this one sound, for example to stop it or to ask how far it has come.
    pub voice: VoiceId,
}

impl SoundStarted {
    /// Tells whether the sound was played by the event with this name.
    pub fn is(&self, event: &str) -> bool {
        self.event == event
    }
}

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
    /// The name of the sound that the event chose, as the bank gives it.
    /// An event with several sounds chooses one of them each time it is played.
    /// This is `None` for a sound that never played, and for a sound that comes from no bank.
    pub sound: Option<String>,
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
    /// The name of the sound that the event chose.
    /// It is written down at the start, because the engine forgets the names of a bank that goes away, and the sounds of this bank end at that moment.
    sound: Option<String>,
    entity: Option<Entity>,
}

/// A sound that has ended, with what was written down about it.
type Ended = (EndedVoice, Option<Started>);

/// The sounds that were started with a name.
#[derive(Debug, Default)]
struct Sounds {
    /// The sounds that have not ended yet.
    started: HashMap<VoiceId, Started>,
    /// The sounds that the game was not told about yet, oldest first.
    /// There are no more than [`MAX_ENDED_VOICES`] of them, because nothing takes them when the systems of the plugin do not run.
    untold: VecDeque<SoundStarted>,
}

/// The sounds that were started with a name, shared between the systems of the game.
#[derive(Debug, Default)]
pub(crate) struct StartedSounds(Mutex<Sounds>);

impl StartedSounds {
    /// If a system panics while it holds this list, the list stays usable, because nothing in it is ever left half-done.
    fn list(&self) -> MutexGuard<'_, Sounds> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a sound with `start`, and writes it down.
    /// `plays` tells whether a sound still plays, and `chosen` tells the name of the sound that the event chose for it.
    ///
    /// The list is held from before the start of the sound.
    /// A sound that cannot play ends at once, and a system on another thread can ask for the ended sounds at that moment.
    /// This system then waits until the sound is written down.
    pub fn start(
        &self,
        event: &str,
        entity: Option<Entity>,
        plays: impl Fn(VoiceId) -> bool,
        chosen: impl FnOnce(VoiceId) -> Option<String>,
        start: impl FnOnce() -> VoiceId,
    ) -> VoiceId {
        let sounds = &mut *self.list();
        let list = &mut sounds.started;
        let voice = start();
        // The engine gives back every sound that ends, so the list stays short.
        // It grows only if the game takes the ended sounds from the engine itself: the plugin then never hears of them, and forgets them here.
        if list.len() >= MAX_ENDED_VOICES && list.len().is_power_of_two() {
            list.retain(|&voice, _| plays(voice));
        }
        let started = Started {
            event: event.to_owned(),
            sound: chosen(voice),
            entity,
        };
        if plays(voice) {
            if sounds.untold.len() == MAX_ENDED_VOICES {
                sounds.untold.pop_front();
            }
            sounds.untold.push_back(SoundStarted {
                event: started.event.clone(),
                sound: started.sound.clone(),
                entity,
                voice,
            });
        }
        list.insert(voice, started);
        voice
    }

    /// Returns the name of the sound that the event chose for `voice`, if this sound was started with a name and has not ended yet.
    pub fn sound(&self, voice: VoiceId) -> Option<String> {
        self.list().started.get(&voice)?.sound.clone()
    }

    /// Takes the sounds that have started since the last call, and the sounds that have ended, and forgets them.
    /// Each ended sound comes with what was written down about it.
    /// The two are taken together, so the end of a sound is never told before its start.
    fn take(&self, engine: &AudioEngine) -> (VecDeque<SoundStarted>, Vec<Ended>) {
        let mut sounds = self.list();
        let untold = std::mem::take(&mut sounds.untold);
        let ended = engine.ended_voices().into_iter();
        let ended = ended.map(|ended| (ended, sounds.started.remove(&ended.voice)));
        (untold, ended.collect())
    }
}

/// Tells the game which sounds have started, and which sounds have ended.
pub(crate) fn tell_sounds(
    engine: Res<SoundEngine>,
    emitters: Query<(Entity, &EmitterLink)>,
    mut starts: MessageWriter<SoundStarted>,
    mut messages: MessageWriter<SoundEnded>,
) {
    let (untold, ended) = engine.started().take(&engine);
    starts.write_batch(untold);
    for (ended, started) in ended {
        let EndedVoice {
            voice,
            emitter,
            why,
            ..
        } = ended;
        let named = || engine.event_sound_name(ended.event?, ended.sound?);
        let (event, sound, entity) = match started {
            Some(started) => (
                Some(started.event),
                started.sound.or_else(named),
                started.entity,
            ),
            // The game started this sound with a function of the engine itself.
            None => {
                let on = |emitter| emitters.iter().find(|(_, link)| link.id() == Some(emitter));
                let entity = emitter.and_then(on).map(|(entity, _)| entity);
                (None, named(), entity)
            }
        };
        messages.write(SoundEnded {
            event,
            sound,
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
        let first = started.start("first", None, |_| true, |_| None, post);
        for _ in 0..3 * MAX_ENDED_VOICES {
            started.start("lost", None, |voice| voice == first, |_| None, post);
        }
        assert!(started.list().started.len() <= MAX_ENDED_VOICES);
        assert_eq!(started.list().untold.len(), 1);
        for _ in 0..MAX_ENDED_VOICES + 1 {
            started.start("more", None, |_| true, |_| None, post);
        }
        // The oldest is forgotten.
        assert_eq!(started.list().untold.len(), MAX_ENDED_VOICES);
        assert!(started.list().untold.iter().all(|sound| sound.is("more")));
        // A sound that still plays is not forgotten.
        assert_eq!(
            started.list().started.remove(&first).unwrap().event,
            "first"
        );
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
                    started.start("shot", None, |_| true, |_| None, post);
                    // The engine keeps the last ended sounds only, so this thread does not go too far ahead.
                    while sent > told.load(Ordering::Relaxed) + 100 {
                        std::thread::yield_now();
                    }
                }
            });
            while told.load(Ordering::Relaxed) < count {
                for (_, started) in started.take(&engine).1 {
                    if started.is_none_or(|started| started.event != "shot") {
                        nameless.fetch_add(1, Ordering::Relaxed);
                    }
                    told.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        assert_eq!(nameless.into_inner(), 0);
        assert!(started.list().started.is_empty());
    }
}
