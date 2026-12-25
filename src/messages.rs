// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The messages that a game sends to the audio engine.
//! A system of the game says what happened, with the names that the sound banks give, and the plugin does the rest at the end of the frame.

use std::collections::HashSet;

use arioso::{VoiceId, VoicePosition};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::bank::SoundBanks;
use crate::engine::{SoundEngine, position};
use crate::place::EmitterLink;

/// What the plugin does with what a game asks for too early.
///
/// A game asks for something too early when it names an event or a parameter of a sound bank that is not in the audio engine yet, while the engine is still taking sound banks.
/// This happens at the start of a game, and for a short time each time a bank is loaded again.
/// The engine cannot play an event that it does not have, so the plugin can only lose what was asked, or keep it for later.
/// Each choice has a cost, and the right choice depends on the game.
///
/// A name that no bank has when the engine has taken every bank is another case: this is a mistake, and what was asked is lost with a warning, whatever this value says.
///
/// ```
/// # use bevy::prelude::*;
/// # use bevy_arioso::{AriosoPlugin, EarlyMessages, Output, PlaySoundEvent};
/// App::new().add_plugins(AriosoPlugin {
///     output: Output::Offline(48_000),
///     early: EarlyMessages::KeepSome,
///     ..default()
/// });
///
/// fn start(mut sounds: MessageWriter<PlaySoundEvent>) {
///     // The music can start late, so it waits for its bank.
///     sounds.write(PlaySoundEvent::new("music").waiting());
///     // A shot that is late is wrong, so it does not wait.
///     sounds.write(PlaySoundEvent::new("shot"));
/// }
/// ```
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EarlyMessages {
    /// Nothing is kept: what the game asked for is lost, and the plugin says so in the log, one time for each name.
    /// This is the value at the start.
    ///
    /// What it gives: nothing is ever heard late, and the game always knows what plays.
    ///
    /// What it costs: the game must wait itself, with [`SoundBankLoaded`](crate::SoundBankLoaded) or [`SoundBanks::is_busy`](crate::SoundBanks::is_busy), before it asks for anything.
    /// A music that is started too early never starts.
    /// A parameter that is set too early stays at the value that its bank gives it, and nothing but the log shows this.
    #[default]
    Lose,
    /// Everything is kept, and done when the bank arrives: every event to play, and the last value of every parameter.
    ///
    /// What it gives: the game asks for what it wants when it wants, and never looks at the banks.
    ///
    /// What it costs: a sound can be heard late, at a moment when it means nothing.
    /// If the engine needs three seconds for its banks, a shot from the first second is heard two seconds after the shot.
    /// Every sound that was kept plays in the same frame, so many of them make one loud burst.
    /// The plugin keeps no more than 1024 events to play, and loses the oldest when there are more.
    KeepAll,
    /// The plugin keeps what cannot surprise, and the game chooses the rest.
    /// The last value of every parameter is kept.
    /// An event to play is kept only if its message says so (see [`PlaySoundEvent::waiting`]).
    ///
    /// What it gives: a music or the sound of a place starts as soon as it can, the parameters are right, and no shot is heard late.
    ///
    /// What it costs: the game must say, for each sound, whether the sound can wait.
    /// An event that does not say so is lost, with a warning in the log.
    KeepSome,
}

/// The most events to play that the plugin keeps for later.
const MOST_KEPT: usize = 1024;

/// What the game asked for too early, and that the plugin keeps until the bank arrives (see [`EarlyMessages`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct Kept {
    /// The last value that was asked for each parameter, for the whole game or for one entity.
    parameters: Vec<SetSoundParameter>,
    /// The events to play, from the one that was asked first.
    plays: Vec<PlaySoundEvent>,
    /// Whether the plugin already said that it lost events because there were too many.
    said_full: bool,
}

impl Kept {
    /// Keeps the value of a parameter.
    /// The value takes the place of the value that was kept before for the same parameter and the same entity.
    fn keep_parameter(&mut self, message: SetSoundParameter) {
        let same = |kept: &&mut SetSoundParameter| {
            kept.parameter == message.parameter && kept.on == message.on
        };
        match self.parameters.iter_mut().find(same) {
            Some(kept) => kept.value = message.value,
            None => self.parameters.push(message),
        }
    }

    /// Keeps an event to play.
    /// Returns whether the oldest event was lost to make room, and this was not said yet.
    fn keep_play(&mut self, message: PlaySoundEvent) -> bool {
        self.plays.push(message);
        if self.plays.len() <= MOST_KEPT {
            return false;
        }
        self.plays.remove(0);
        !std::mem::replace(&mut self.said_full, true)
    }

    /// Forgets the events to play that have this name: the game asked to stop them before they started.
    fn forget_event(&mut self, event: &str) {
        self.plays.retain(|kept| kept.event != event);
    }

    /// Forgets the events to play on this entity: the game asked to stop the sounds of the entity before they started.
    fn forget_entity(&mut self, entity: Entity) {
        self.plays
            .retain(|kept| kept.from != SoundPlace::On(entity));
    }
}

/// What a system needs to know what is too early, and to keep it.
#[derive(SystemParam)]
pub(crate) struct Early<'w> {
    banks: Res<'w, SoundBanks>,
    choice: Res<'w, EarlyMessages>,
    kept: ResMut<'w, Kept>,
}

impl Early<'_> {
    /// Tells whether a name that the engine does not have can still arrive, and the game said to keep something for it.
    fn keeps(&self) -> bool {
        self.banks.is_busy() && *self.choice != EarlyMessages::Lose
    }

    /// Tells whether this event to play, with a name that the engine does not have, is kept for later.
    fn keeps_play(&self, message: &PlaySoundEvent) -> bool {
        self.banks.is_busy()
            && match *self.choice {
                EarlyMessages::Lose => false,
                EarlyMessages::KeepAll => true,
                EarlyMessages::KeepSome => message.waits,
            }
    }
}

/// The place that a sound comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum SoundPlace {
    /// No place: the sound is the same in both ears, at full volume.
    /// This is for music, and for the sounds of the user interface.
    #[default]
    Nowhere,
    /// A place in the world.
    /// The sound stays at this place.
    At(Vec3),
    /// An entity.
    /// If the entity has a [`SoundEmitter`](crate::SoundEmitter), the sound follows the entity and uses the values that the entity has for the parameters.
    /// If not, the sound is played at the place where the entity is now, and it stays there.
    On(Entity),
}

/// Plays an event of a sound bank.
///
/// ```
/// # use bevy::prelude::*;
/// # use bevy_arioso::PlaySoundEvent;
/// fn shoot(mut sounds: MessageWriter<PlaySoundEvent>, guns: Query<Entity, With<Name>>) {
///     for gun in &guns {
///         sounds.write(PlaySoundEvent::on("shot", gun));
///     }
/// }
/// ```
#[derive(Message, Debug, Clone, PartialEq)]
pub struct PlaySoundEvent {
    /// The name of the event in a loaded bank.
    pub event: String,
    /// The place that the sound comes from.
    pub from: SoundPlace,
    /// Whether the sound can wait for its bank and start late (see [`PlaySoundEvent::waiting`]).
    pub waits: bool,
    /// The place in the sound where it starts, in seconds from the start of the recording (see [`PlaySoundEvent::starting_at`]).
    pub start: f64,
}

impl PlaySoundEvent {
    /// Plays the event with no place: the sound is the same in both ears.
    pub fn new(event: impl Into<String>) -> Self {
        Self {
            event: event.into(),
            from: SoundPlace::Nowhere,
            waits: false,
            start: 0.0,
        }
    }

    /// Plays the event at a place in the world.
    pub fn at(event: impl Into<String>, place: Vec3) -> Self {
        Self {
            event: event.into(),
            from: SoundPlace::At(place),
            waits: false,
            start: 0.0,
        }
    }

    /// Plays the event on an entity.
    pub fn on(event: impl Into<String>, entity: Entity) -> Self {
        Self {
            event: event.into(),
            from: SoundPlace::On(entity),
            waits: false,
            start: 0.0,
        }
    }

    /// Says that the sound can wait for its bank: if the game asks for the event too early, the event plays when its bank arrives.
    /// This is right for a music, and for the sound of a place.
    /// This is wrong for a sound that goes with something that the player sees, because the sound would come after it.
    ///
    /// The plugin does this only when [`EarlyMessages`] is [`EarlyMessages::KeepSome`].
    /// With [`EarlyMessages::KeepAll`], every event waits, and with [`EarlyMessages::Lose`], no event waits.
    ///
    /// An event that waits is played on its entity where the entity is when the bank arrives.
    /// If the entity is gone by then, the event is not played.
    /// A [`StopSoundEvent`] for the same event, or a [`StopSoundEmitter`] for the entity, makes the event not start at all.
    pub fn waiting(self) -> Self {
        Self {
            waits: true,
            ..self
        }
    }

    /// Starts the sound at another place than its start, in seconds from the start of the recording.
    /// With this, a music goes on from the place where it was when the player left.
    /// To know this place, see [`AudioEngine::voice_progress`](arioso::AudioEngine::voice_progress).
    ///
    /// In a sound that loops, a place after the end of the part that repeats is a place in a later lap.
    /// Another sound that starts after its end ends at once.
    /// A place that is before the start, or that is not a finite number, is the start.
    pub fn starting_at(self, seconds: f64) -> Self {
        Self {
            start: seconds,
            ..self
        }
    }
}

/// Stops every sound that an event is playing.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct StopSoundEvent {
    /// The name of the event in a loaded bank.
    pub event: String,
    /// The time over which the sounds go out, in seconds.
    /// With no time, each sound goes out over the time that the event gives to its sounds.
    pub fade: Option<f32>,
}

impl StopSoundEvent {
    /// Stops the sounds of the event, over the time that the event gives to its sounds.
    pub fn new(event: impl Into<String>) -> Self {
        Self {
            event: event.into(),
            fade: None,
        }
    }

    /// Stops the sounds of the event over this number of seconds.
    pub fn over(event: impl Into<String>, seconds: f32) -> Self {
        Self {
            event: event.into(),
            fade: Some(seconds),
        }
    }
}

/// Stops every sound that plays on an entity that has a [`SoundEmitter`](crate::SoundEmitter).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopSoundEmitter {
    /// The entity whose sounds stop.
    pub emitter: Entity,
}

/// Gives a value to a parameter of a sound bank.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct SetSoundParameter {
    /// The name of the parameter in a loaded bank.
    pub parameter: String,
    /// The new value.
    pub value: f32,
    /// The entity that gets this value as its own value, if there is one.
    /// The entity must have a [`SoundEmitter`](crate::SoundEmitter).
    /// With no entity, the value is for the whole game.
    pub on: Option<Entity>,
}

impl SetSoundParameter {
    /// Gives a value to the parameter for the whole game.
    pub fn new(parameter: impl Into<String>, value: f32) -> Self {
        Self {
            parameter: parameter.into(),
            value,
            on: None,
        }
    }

    /// Gives to one entity its own value of the parameter.
    /// The sounds that play on this entity use this value, and the other sounds do not.
    pub fn on(parameter: impl Into<String>, value: f32, entity: Entity) -> Self {
        Self {
            parameter: parameter.into(),
            value,
            on: Some(entity),
        }
    }
}

/// The names that the game used and that no loaded bank has.
/// The plugin says each of these names one time in the log, and not at every frame.
#[derive(Default)]
pub(crate) struct Unknown {
    /// The names that were used when the engine had every bank.
    missing: HashSet<String>,
    /// The names that were used while the engine was still taking banks.
    /// The bank that has such a name can be one of these banks, so this is another warning.
    early: HashSet<String>,
}

impl Unknown {
    /// Writes in the log that no loaded bank has this name, if this was not written before.
    /// `banks` tells whether the engine still has banks to take.
    fn say(&mut self, what: &str, name: &str, banks: &SoundBanks) {
        if let Some(warning) = self.warning(what, name, banks.is_busy()) {
            warn!("{warning}");
        }
    }

    /// Returns what to write in the log, or nothing if it was written before.
    fn warning(&mut self, what: &str, name: &str, loading: bool) -> Option<String> {
        let key = format!("{what} {name}");
        if loading {
            self.early.insert(key).then(|| {
                format!(
                    "no loaded sound bank has {what} named \"{name}\" yet, and the audio engine is still taking sound banks: what the game asked for is lost"
                )
            })
        } else {
            self.missing
                .insert(key)
                .then(|| format!("no loaded sound bank has {what} named \"{name}\""))
        }
    }
}

/// Gives to the audio engine the values of the parameters that the game sent.
pub(crate) fn set_parameters(
    engine: Res<SoundEngine>,
    mut messages: MessageReader<SetSoundParameter>,
    emitters: Query<&EmitterLink>,
    mut early: Early,
    mut unknown: Local<Unknown>,
) {
    // The values that were kept come first, because the game asked for them first.
    let waiting = std::mem::take(&mut early.kept.parameters);
    for message in waiting.into_iter().chain(messages.read().cloned()) {
        let Some(parameter) = engine.find_parameter(&message.parameter) else {
            if early.keeps() {
                early.kept.keep_parameter(message);
            } else {
                unknown.say("a parameter", &message.parameter, &early.banks);
            }
            continue;
        };
        match message.on {
            None => engine.set_parameter(parameter, message.value),
            Some(entity) => match emitters.get(entity).ok().and_then(EmitterLink::id) {
                Some(emitter) => engine.set_emitter_parameter(emitter, parameter, message.value),
                None => warn!(
                    "{entity} has no SoundEmitter: it cannot have its own value of \"{}\"",
                    message.parameter
                ),
            },
        }
    }
}

/// Stops the sounds that the game asked to stop.
pub(crate) fn stop_sounds(
    engine: Res<SoundEngine>,
    mut events: MessageReader<StopSoundEvent>,
    mut stopped: MessageReader<StopSoundEmitter>,
    emitters: Query<&EmitterLink>,
    mut early: Early,
    mut unknown: Local<Unknown>,
) {
    for message in events.read() {
        let Some(event) = engine.find_event(&message.event) else {
            if early.keeps() {
                // No sound of this event plays yet, so the only thing to stop is what waits to start.
                early.kept.forget_event(&message.event);
            } else {
                unknown.say("an event", &message.event, &early.banks);
            }
            continue;
        };
        match message.fade {
            Some(seconds) => engine.fade_out_event(event, seconds),
            None => engine.stop_event(event),
        }
    }
    for message in stopped.read() {
        early.kept.forget_entity(message.emitter);
        if let Some(emitter) = emitters.get(message.emitter).ok().and_then(EmitterLink::id) {
            engine.stop_emitter(emitter);
        }
    }
}

/// Plays the events that the game asked for.
pub(crate) fn play_events(
    engine: Res<SoundEngine>,
    mut messages: MessageReader<PlaySoundEvent>,
    emitters: Query<&EmitterLink>,
    places: Query<&GlobalTransform>,
    mut early: Early,
    mut unknown: Local<Unknown>,
) {
    // The events that were kept come first, because the game asked for them first.
    let waiting = std::mem::take(&mut early.kept.plays);
    for message in waiting.into_iter().chain(messages.read().cloned()) {
        let Some(event) = engine.find_event(&message.event) else {
            if !early.keeps_play(&message) {
                unknown.say("an event", &message.event, &early.banks);
            } else if early.kept.keep_play(message) {
                warn!(
                    "more than {MOST_KEPT} events wait for their sound bank: the oldest are lost"
                );
            }
            continue;
        };
        let entity = match message.from {
            SoundPlace::On(entity) => Some(entity),
            _ => None,
        };
        // A sound that nobody has heard yet goes to its place directly, so the start of the sound is not heard.
        let start = |post: &dyn Fn() -> VoiceId| {
            let voice = engine.start(&message.event, entity, post);
            if message.start != 0.0 {
                engine.seek(voice, message.start);
            }
        };
        let from = match message.from {
            SoundPlace::Nowhere => VoicePosition::Fixed,
            SoundPlace::At(place) => VoicePosition::Spatial(position(place)),
            SoundPlace::On(entity) => {
                if let Some(emitter) = emitters.get(entity).ok().and_then(EmitterLink::id) {
                    start(&|| engine.post_event_on(emitter, event));
                    continue;
                }
                let Ok(transform) = places.get(entity) else {
                    warn!(
                        "{entity} has no place: \"{}\" cannot be played on it",
                        message.event
                    );
                    continue;
                };
                VoicePosition::Spatial(position(transform.translation()))
            }
        };
        start(&|| engine.post_event(event, from));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plugin_keeps_the_last_value_of_each_parameter() {
        let mut kept = Kept::default();
        let car = Entity::from_raw_u32(7).unwrap();
        kept.keep_parameter(SetSoundParameter::new("revs", 0.9));
        kept.keep_parameter(SetSoundParameter::new("depth", 2.0));
        kept.keep_parameter(SetSoundParameter::on("revs", 0.5, car));
        kept.keep_parameter(SetSoundParameter::new("revs", 0.25));
        // The value for the whole game and the value of one entity are two values.
        assert_eq!(
            kept.parameters,
            [
                SetSoundParameter::new("revs", 0.25),
                SetSoundParameter::new("depth", 2.0),
                SetSoundParameter::on("revs", 0.5, car),
            ]
        );
    }

    #[test]
    fn the_plugin_keeps_the_events_in_order_and_forgets_the_ones_that_are_stopped() {
        let mut kept = Kept::default();
        let car = Entity::from_raw_u32(7).unwrap();
        let bird = Entity::from_raw_u32(8).unwrap();
        for message in [
            PlaySoundEvent::new("music"),
            PlaySoundEvent::on("motor", car),
            PlaySoundEvent::on("song", bird),
            PlaySoundEvent::at("motor", Vec3::X),
            PlaySoundEvent::on("horn", car),
        ] {
            assert!(!kept.keep_play(message));
        }
        let names = |kept: &Kept| -> Vec<String> {
            kept.plays.iter().map(|play| play.event.clone()).collect()
        };
        assert_eq!(names(&kept), ["music", "motor", "song", "motor", "horn"]);
        // The game stops an event before it started: every sound of this event that waits is forgotten.
        kept.forget_event("motor");
        assert_eq!(names(&kept), ["music", "song", "horn"]);
        // The game stops the sounds of an entity: what waits to play on this entity is forgotten, and nothing else.
        kept.forget_entity(car);
        assert_eq!(names(&kept), ["music", "song"]);
        kept.forget_entity(car);
        kept.forget_event("no such event");
        assert_eq!(names(&kept), ["music", "song"]);
    }

    #[test]
    fn the_plugin_keeps_no_more_events_than_it_says() {
        let mut kept = Kept::default();
        for count in 0..MOST_KEPT {
            assert!(!kept.keep_play(PlaySoundEvent::new(format!("event {count}"))));
        }
        assert_eq!(kept.plays.len(), MOST_KEPT);
        // One more: the oldest is lost, and the plugin says so one time only.
        assert!(kept.keep_play(PlaySoundEvent::new("one more")));
        assert!(!kept.keep_play(PlaySoundEvent::new("and one more")));
        assert_eq!(kept.plays.len(), MOST_KEPT);
        assert_eq!(kept.plays[0].event, "event 2");
        assert_eq!(kept.plays[MOST_KEPT - 1].event, "and one more");
    }

    #[test]
    fn an_event_waits_for_its_bank_only_if_its_message_says_so() {
        let car = Entity::from_raw_u32(7).unwrap();
        for message in [
            PlaySoundEvent::new("music"),
            PlaySoundEvent::at("music", Vec3::X),
            PlaySoundEvent::on("music", car),
        ] {
            assert!(!message.waits);
            let waiting = message.clone().waiting();
            assert!(waiting.waits);
            assert_eq!(
                (&waiting.event, waiting.from),
                (&message.event, message.from)
            );
        }
        assert_eq!(EarlyMessages::default(), EarlyMessages::Lose);
    }

    #[test]
    fn a_name_that_is_used_too_early_has_its_own_warning() {
        let mut unknown = Unknown::default();
        // While the engine takes banks, the warning says so, one time for each name.
        let early = unknown.warning("an event", "music", true).unwrap();
        assert!(early.contains("\"music\"") && early.contains("still taking sound banks"));
        assert_eq!(unknown.warning("an event", "music", true), None);
        assert!(unknown.warning("an event", "steps", true).is_some());
        // A parameter and an event can have the same name.
        assert!(unknown.warning("a parameter", "music", true).is_some());

        // When the engine has every bank and the name is still not there, the plain warning is written.
        // The warning from before does not hide it.
        let missing = unknown.warning("an event", "music", false).unwrap();
        assert_eq!(missing, "no loaded sound bank has an event named \"music\"");
        assert_eq!(unknown.warning("an event", "music", false), None);
        // And the plain warning does not hide a later warning of the other kind.
        assert!(unknown.warning("an event", "later", false).is_some());
        assert!(unknown.warning("an event", "later", true).is_some());
    }
}
