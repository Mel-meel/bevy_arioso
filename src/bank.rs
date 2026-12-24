// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sound banks as assets of Bevy.
//! The game loads a bank with the asset server, and the plugin gives the bank to the audio engine.
//! When the file of a bank changes while the game runs, the plugin gives the new bank to the engine.
//!
//! The engine decodes the sounds of a bank when it takes the bank, and this takes time.
//! So the engine takes each bank in a task, away from the main thread, and the game does not wait.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use arioso::{Bank, BankError, BankId, BankTarget, DescriptionError};
use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, ParseAssetPathError, ReadAssetBytesError};
use bevy::prelude::*;
use bevy::tasks::futures::check_ready;
use bevy::tasks::{AsyncComputeTaskPool, Task, TaskPool};

use crate::engine::SoundEngine;

/// The first bytes of a bank that the `arioso-bank` tool made.
const MADE_BANK: &[u8] = b"ARIOBANK";

/// A sound bank: recordings, buses with their effects, events, parameters, and what the parameters control.
/// Each of these things has a name, and the game uses the names.
///
/// The plugin gives each bank to the audio engine when the bank is loaded.
/// The engine takes the bank away from the main thread, so the bank is ready a short time later (see [`SoundBankLoaded`]).
/// The bank stays in the engine for as long as the game keeps a strong handle to the asset.
/// When the last strong handle is dropped, the plugin removes the bank from the engine.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct SoundBank {
    /// The bank is shared with the task that gives it to the engine, so that its sounds are not copied.
    bank: Arc<Bank>,
}

impl SoundBank {
    /// Returns the bank, as the engine reads it.
    pub fn bank(&self) -> &Bank {
        &self.bank
    }

    /// Returns the bank, to change it.
    /// When the game changes a bank through its asset, the plugin gives the changed bank to the engine.
    pub fn bank_mut(&mut self) -> &mut Bank {
        Arc::make_mut(&mut self.bank)
    }
}

impl From<Bank> for SoundBank {
    fn from(bank: Bank) -> Self {
        Self {
            bank: Arc::new(bank),
        }
    }
}

/// Reads a sound bank from a file.
/// The file is a bank that the `arioso-bank` tool made (`.bank`), or the description of a bank in text (`.bank.ron`).
/// A description names the files of its sounds, and these names are relative to the place of the description.
#[derive(Default, TypePath)]
pub struct SoundBankLoader;

/// The reason why a sound bank cannot be read.
#[derive(Debug)]
pub enum SoundBankError {
    /// The file of the bank cannot be read.
    Read(std::io::Error),
    /// The bank is damaged, or it is not a bank.
    Bank(BankError),
    /// The description is not text.
    NotText(std::str::Utf8Error),
    /// The description has a mistake: the error gives the line and the column.
    Description(DescriptionError),
    /// The description names a sound file in a way that is not a path of an asset.
    SoundPath(String, ParseAssetPathError),
    /// A sound file that the description names cannot be read.
    Sound(String, Box<ReadAssetBytesError>),
}

impl fmt::Display for SoundBankError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(f, "cannot read the bank: {error}"),
            Self::Bank(error) => write!(f, "the bank is not valid: {error}"),
            Self::NotText(error) => write!(f, "the description is not text: {error}"),
            Self::Description(error) => write!(f, "the description has a mistake: {error}"),
            Self::SoundPath(file, error) => {
                write!(f, "\"{file}\" is not a path to a sound file: {error}")
            }
            Self::Sound(file, error) => write!(f, "cannot read the sound file \"{file}\": {error}"),
        }
    }
}

impl std::error::Error for SoundBankError {}

impl From<std::io::Error> for SoundBankError {
    fn from(error: std::io::Error) -> Self {
        Self::Read(error)
    }
}

impl AssetLoader for SoundBankLoader {
    type Asset = SoundBank;
    type Settings = ();
    type Error = SoundBankError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        load_context: &mut LoadContext<'_>,
    ) -> Result<SoundBank, SoundBankError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        if bytes.starts_with(MADE_BANK) {
            let bank = Bank::from_bytes(&bytes).map_err(SoundBankError::Bank)?;
            return Ok(SoundBank::from(bank));
        }
        let description = std::str::from_utf8(&bytes).map_err(SoundBankError::NotText)?;
        // The description is read one time with no sound in it.
        // This finds every mistake of the description first, and it gives the names of the sound files.
        let mut files = Vec::new();
        let mut bank = Bank::from_description(description, |file| {
            files.push(file.to_owned());
            Ok(Vec::new())
        })
        .map_err(SoundBankError::Description)?;
        // Then each sound file is read through the asset server.
        // So the bank is loaded again when one of its sound files changes.
        for (sound, file) in bank.sounds.iter_mut().zip(files) {
            let path = match load_context.path().resolve_embed_str(&file) {
                Ok(path) => path,
                Err(error) => return Err(SoundBankError::SoundPath(file, error)),
            };
            sound.data = match load_context.read_asset_bytes(path).await {
                Ok(data) => data,
                Err(error) => return Err(SoundBankError::Sound(file, Box::new(error))),
            };
        }
        Ok(SoundBank::from(bank))
    }

    fn extensions(&self) -> &[&str] {
        &["bank", "bank.ron"]
    }
}

/// Sent when the audio engine has taken a sound bank.
/// From this moment, the game can use the names of the bank.
/// The message is sent again each time the bank is loaded again, for example after its file changed.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundBankLoaded {
    /// The bank that the engine has taken.
    pub bank: AssetId<SoundBank>,
}

/// Sent when the audio engine has refused a sound bank.
/// The bank has a mistake: for example, one of its events plays into a bus that no loaded bank has.
/// The plugin also writes the mistake in the log.
/// The message is sent again each time the engine refuses the bank again.
///
/// A file that cannot be read as a bank is another case.
/// Bevy itself tells about it, with the load state of the asset.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct SoundBankRefused {
    /// The bank that the engine has refused.
    pub bank: AssetId<SoundBank>,
    /// Why the engine has refused the bank.
    pub error: BankError,
}

/// The sound banks that the plugin gives to the audio engine, in the order in which the engine takes them.
///
/// The engine takes one bank at a time, in a task that runs away from the main thread.
/// A bank can name the buses, the parameters and the events of a bank that was loaded before it, so the order counts.
/// When a bank changes or goes away, the banks that use its names go out of the engine and come back after it.
/// The other banks stay in the engine, and their sounds play on.
#[derive(Resource, Default)]
pub struct SoundBanks {
    given: Vec<Given>,
    /// The bank that the engine is taking now, if there is one.
    taking: Option<Taking>,
}

/// One bank that the plugin gives to the engine.
struct Given {
    asset: AssetId<SoundBank>,
    state: State,
    /// The names that the bank gives and uses, as the bank was when the plugin last read it.
    names: Names,
}

/// A kind of thing that has a name in the engine.
/// Two things of the same kind cannot have the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Bus,
    Parameter,
    Event,
    /// A sound that is decoded while it plays.
    Stream,
}

/// The names that a bank gives to its own things, and the names of other banks that it uses.
/// With them, the plugin knows which banks rest on which banks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Names {
    gives: HashSet<(Kind, String)>,
    /// The names that the bank uses and does not give itself.
    uses: HashSet<(Kind, String)>,
}

impl Names {
    fn of(bank: &Bank) -> Self {
        let mut gives = HashSet::new();
        let mut uses = HashSet::new();
        let mut give = |kind, name: &str| gives.insert((kind, name.to_owned()));
        // A bus with no name is the master, which no bank gives.
        let mut name = |kind, name: &str| !name.is_empty() && uses.insert((kind, name.to_owned()));
        for sound in bank.sounds.iter().filter(|sound| sound.streamed) {
            give(Kind::Stream, &sound.name);
        }
        for parameter in &bank.parameters {
            give(Kind::Parameter, &parameter.name);
        }
        for bus in &bank.buses {
            give(Kind::Bus, &bus.name);
            name(Kind::Bus, &bus.output);
            for (to, _) in &bus.sends {
                name(Kind::Bus, to);
            }
        }
        for event in &bank.events {
            give(Kind::Event, &event.name);
            name(Kind::Bus, &event.bus);
            if let Some((to, _)) = &event.send {
                name(Kind::Bus, to);
            }
        }
        for binding in &bank.bindings {
            name(Kind::Parameter, &binding.parameter);
            match &binding.target {
                BankTarget::BusGain(bus) | BankTarget::Effect { bus, .. } => name(Kind::Bus, bus),
                BankTarget::EventGain(event) | BankTarget::EventPitch(event) => {
                    name(Kind::Event, event)
                }
            };
        }
        uses.retain(|name| !gives.contains(name));
        Self { gives, uses }
    }

    /// Tells whether this bank uses a name that `other` gives.
    fn rests_on(&self, other: &Names) -> bool {
        self.uses.iter().any(|name| other.gives.contains(name))
    }

    /// Tells whether this bank and `other` give the same name to two things of the same kind.
    /// The engine refuses the second of two such banks.
    fn clashes_with(&self, other: &Names) -> bool {
        self.gives.iter().any(|name| other.gives.contains(name))
    }
}

/// Where a bank is on its way into the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// The engine does not have the bank yet: the bank waits for its turn, or the engine is taking it now.
    Waiting,
    /// The engine has the bank.
    Taken(BankId),
    /// The engine refused the bank.
    Refused,
}

/// The work of the engine on one bank, away from the main thread.
struct Taking {
    asset: AssetId<SoundBank>,
    task: Task<Result<BankId, BankError>>,
    /// Says whether the result is still wanted.
    /// The bank can change or go away while the engine takes it, and the engine cannot stop in the middle.
    /// The plugin then lets the engine finish, and removes at once what the engine took.
    wanted: bool,
}

impl SoundBanks {
    /// Tells whether the audio engine has this bank now.
    /// The answer is `false` while the engine is still taking the bank, and when the engine refused the bank.
    pub fn is_loaded(&self, bank: impl Into<AssetId<SoundBank>>) -> bool {
        let bank = bank.into();
        self.given
            .iter()
            .any(|given| given.asset == bank && matches!(given.state, State::Taken(_)))
    }

    /// Returns the number of banks that the audio engine has now.
    pub fn loaded_count(&self) -> usize {
        self.given
            .iter()
            .filter(|given| matches!(given.state, State::Taken(_)))
            .count()
    }

    /// Returns the number of banks that the audio engine does not have yet and has not refused.
    /// When this number is zero, every bank that can be loaded is loaded.
    pub fn pending_count(&self) -> usize {
        self.given
            .iter()
            .filter(|given| given.state == State::Waiting)
            .count()
    }

    /// Tells whether the audio engine has refused this bank (see [`SoundBankRefused`]).
    /// The answer is `false` again when the bank changes, because the engine then tries the changed bank.
    pub fn is_refused(&self, bank: impl Into<AssetId<SoundBank>>) -> bool {
        let bank = bank.into();
        self.given
            .iter()
            .any(|given| given.asset == bank && given.state == State::Refused)
    }

    /// Tells whether the engine is at work on a bank, or has a bank to take.
    /// A game can show a loading screen for as long as this is `true`.
    pub fn is_busy(&self) -> bool {
        self.taking.is_some() || self.pending_count() > 0
    }

    /// Takes into account that a bank is new, has changed or has gone away.
    /// `now` holds the names of the bank as it is now, or nothing if the bank has gone away.
    ///
    /// The bank goes out of the engine, and it waits for the engine again if it is still there.
    /// The banks that use its names do the same: they go out before the bank, and they come back after it.
    /// The other banks stay in the engine.
    fn again(&mut self, engine: &SoundEngine, asset: AssetId<SoundBank>, now: Option<Names>) {
        let place = self.given.iter().position(|given| given.asset == asset);
        if place.is_none() && now.is_none() {
            return;
        }
        // The names that the bank gave when the other banks were given to the engine.
        let before = place.map(|place| self.given[place].names.clone());
        let before = before.unwrap_or_default();
        let after = now.clone().unwrap_or_default();

        // Find the banks that go again with this bank.
        // A bank can rest on a bank that goes again with this bank, so the search goes on until it finds nothing new.
        let mut again = vec![false; self.given.len()];
        loop {
            let mut found = false;
            for other in 0..self.given.len() {
                if Some(other) == place || again[other] {
                    continue;
                }
                let Given { state, names, .. } = &self.given[other];
                let in_engine = matches!(state, State::Taken(_));
                let rests = names.rests_on(&before)
                    || (0..self.given.len())
                        .any(|bank| again[bank] && names.rests_on(&self.given[bank].names));
                // A bank that the engine does not have can find what it needs in the bank as it is now.
                let hopes = !in_engine && names.rests_on(&after);
                // A bank that the engine refused can have a name that the bank had, and that is free now.
                let freed = *state == State::Refused && names.clashes_with(&before);
                if rests || hopes || freed {
                    again[other] = true;
                    found = true;
                }
            }
            if !found {
                break;
            }
        }

        // The banks go out of the engine, the last bank first.
        // A bank is after the banks that it rests on, so it goes out before them.
        for bank in (0..self.given.len()).rev() {
            if !again[bank] && Some(bank) != place {
                continue;
            }
            let given = &mut self.given[bank];
            if let State::Taken(taken) = given.state {
                engine.unload_bank(taken);
            }
            given.state = State::Waiting;
            // What the engine is taking now is the bank as it was, or it rests on a bank as it was.
            if let Some(taking) = &mut self.taking
                && taking.asset == given.asset
            {
                taking.wanted = false;
            }
        }

        // The bank goes after the banks that stay, because it can use any of their names now.
        // The banks that rest on it go after it, in the order that they had.
        let mut stay = Vec::new();
        let mut follow = Vec::new();
        for (bank, given) in std::mem::take(&mut self.given).into_iter().enumerate() {
            if Some(bank) == place {
                continue;
            } else if again[bank] {
                follow.push(given);
            } else {
                stay.push(given);
            }
        }
        if let Some(names) = now {
            stay.push(Given {
                asset,
                state: State::Waiting,
                names,
            });
        }
        stay.extend(follow);
        self.given = stay;
    }

    /// Looks at the work of the engine on a bank, and takes its result if the work is done.
    fn finish(
        &mut self,
        engine: &SoundEngine,
        loaded: &mut MessageWriter<SoundBankLoaded>,
        refused: &mut MessageWriter<SoundBankRefused>,
    ) {
        let Some(taking) = &mut self.taking else {
            return;
        };
        let Some(result) = check_ready(&mut taking.task) else {
            return;
        };
        let Taking { asset, wanted, .. } = self.taking.take().expect("there is a bank");
        let given = self.given.iter_mut().find(|given| given.asset == asset);
        match (result, given) {
            (Ok(taken), Some(given)) if wanted => {
                given.state = State::Taken(taken);
                loaded.write(SoundBankLoaded { bank: asset });
            }
            // The bank changed or went away while the engine took it.
            (Ok(taken), _) => engine.unload_bank(taken),
            (Err(error), Some(given)) if wanted => {
                error!("the audio engine refuses a sound bank: {error}");
                given.state = State::Refused;
                refused.write(SoundBankRefused { bank: asset, error });
            }
            (Err(_), _) => {}
        }
    }

    /// Gives to the engine the first bank that waits, if the engine is not taking a bank now.
    fn start(&mut self, engine: &SoundEngine, banks: &Assets<SoundBank>) {
        if self.taking.is_some() {
            return;
        }
        for given in &mut self.given {
            if given.state != State::Waiting {
                continue;
            }
            let Some(bank) = banks.get(given.asset) else {
                // The asset is gone, and the plugin is about to be told so.
                given.state = State::Refused;
                continue;
            };
            let (engine, bank) = (engine.shared(), Arc::clone(&bank.bank));
            // An application with no plugin for the tasks has no pool yet.
            let pool = AsyncComputeTaskPool::get_or_init(TaskPool::default);
            self.taking = Some(Taking {
                asset: given.asset,
                task: pool.spawn(async move { engine.load_bank(&bank) }),
                wanted: true,
            });
            return;
        }
    }
}

/// Gives each sound bank to the audio engine when the bank is loaded, when it changes and when it goes away.
pub(crate) fn follow_banks(
    mut changes: MessageReader<AssetEvent<SoundBank>>,
    banks: Res<Assets<SoundBank>>,
    engine: Res<SoundEngine>,
    mut given: ResMut<SoundBanks>,
    mut loaded: MessageWriter<SoundBankLoaded>,
    mut refused: MessageWriter<SoundBankRefused>,
) {
    for change in changes.read() {
        match *change {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                let names = banks.get(id).map(|bank| Names::of(bank.bank()));
                given.again(&engine, id, Some(names.unwrap_or_default()));
            }
            AssetEvent::Removed { id } => given.again(&engine, id, None),
            AssetEvent::Unused { .. } | AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }
    // Most frames have nothing to do here, and they must not mark the resource as changed.
    if !given.is_busy() {
        return;
    }
    given.finish(&engine, &mut loaded, &mut refused);
    given.start(&engine, &banks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use arioso::{BankBinding, BankBus, BankEvent, BankParameter, BankSound, Curve};

    fn name(kind: Kind, name: &str) -> (Kind, String) {
        (kind, name.to_owned())
    }

    #[test]
    fn the_names_of_a_bank_are_the_names_that_it_gives_and_the_names_that_it_uses() {
        let bank = Bank {
            sounds: vec![BankSound::new("step", Vec::new()), {
                let mut song = BankSound::new("song", Vec::new());
                song.streamed = true;
                song
            }],
            buses: vec![
                BankBus {
                    output: "world".to_owned(),
                    sends: vec![("room".to_owned(), 0.5), ("own".to_owned(), 0.5)],
                    ..BankBus::new("creatures")
                },
                // This bus plays into the master, which has no name.
                BankBus::new("own"),
            ],
            parameters: vec![BankParameter::new("fear", 0.0)],
            events: vec![
                BankEvent {
                    bus: "creatures".to_owned(),
                    send: Some(("echo".to_owned(), 0.2)),
                    ..BankEvent::new("call", ["step"])
                },
                BankEvent::new("music", ["song"]),
            ],
            bindings: vec![
                BankBinding {
                    parameter: "fear".to_owned(),
                    target: BankTarget::EventPitch("call".to_owned()),
                    curve: Curve::linear((0.0, 1.0), (1.0, 2.0)),
                },
                BankBinding {
                    parameter: "depth".to_owned(),
                    target: BankTarget::BusGain("sea".to_owned()),
                    curve: Curve::linear((0.0, 1.0), (1.0, 0.0)),
                },
                BankBinding {
                    parameter: "depth".to_owned(),
                    target: BankTarget::EventGain("waves".to_owned()),
                    curve: Curve::linear((0.0, 1.0), (1.0, 0.0)),
                },
            ],
        };
        let names = Names::of(&bank);
        assert_eq!(
            names.gives,
            HashSet::from([
                name(Kind::Stream, "song"),
                name(Kind::Bus, "creatures"),
                name(Kind::Bus, "own"),
                name(Kind::Parameter, "fear"),
                name(Kind::Event, "call"),
                name(Kind::Event, "music"),
            ])
        );
        // The names that the bank gives itself are not counted, and the master is not counted.
        assert_eq!(
            names.uses,
            HashSet::from([
                name(Kind::Bus, "world"),
                name(Kind::Bus, "room"),
                name(Kind::Bus, "echo"),
                name(Kind::Parameter, "depth"),
                name(Kind::Bus, "sea"),
                name(Kind::Event, "waves"),
            ])
        );
    }

    #[test]
    fn a_bank_rests_on_the_bank_that_gives_a_name_of_the_same_kind() {
        let world = Names::of(&Bank {
            buses: vec![BankBus::new("world")],
            ..Bank::default()
        });
        let uses_the_bus = Names::of(&Bank {
            sounds: vec![BankSound::new("step", Vec::new())],
            events: vec![BankEvent {
                bus: "world".to_owned(),
                ..BankEvent::new("call", ["step"])
            }],
            ..Bank::default()
        });
        // An event with the same name as the bus is another kind of thing.
        let same_word = Names::of(&Bank {
            sounds: vec![BankSound::new("step", Vec::new())],
            events: vec![BankEvent::new("world", ["step"])],
            ..Bank::default()
        });
        assert!(uses_the_bus.rests_on(&world) && !world.rests_on(&uses_the_bus));
        assert!(!same_word.rests_on(&world) && !same_word.clashes_with(&world));
        assert!(world.clashes_with(&world.clone()));
        assert!(!uses_the_bus.clashes_with(&world));
    }
}
