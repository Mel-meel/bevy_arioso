// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The plugin in an application with no window and no output device.
//! The tests ask the engine for its sound themselves, so nothing is heard when they run.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use arioso::{Attenuation, Bank, BankBinding, BankEvent, BankParameter, BankSound, BankTarget};
use arioso::{BankBus, BankError, Curve};
use bevy::asset::LoadState;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy_arioso::prelude::*;

/// The sample rate of the engine in these tests.
const RATE: u32 = 48_000;

/// An application with the plugin, and an engine that plays to the test and not to a device.
/// The assets are read from `folder`.
/// Each frame lasts a fiftieth of a second.
fn app_in(folder: &Path) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        AssetPlugin {
            file_path: folder.to_string_lossy().into_owned(),
            ..default()
        },
        AriosoPlugin {
            output: Output::Offline(RATE),
            ..default()
        },
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        20,
    )));
    app.init_resource::<Ready>().add_systems(Update, note_ready);
    app.init_resource::<Refusals>()
        .add_systems(Update, note_refused);
    app.init_resource::<Endings>()
        .add_systems(Update, note_ended);
    app.init_resource::<Starts>()
        .add_systems(Update, note_started);
    app
}

/// The banks that the game was told the engine refused, with the reason, in the order in which it was told.
#[derive(Resource, Default)]
struct Refusals(Vec<SoundBankRefused>);

fn note_refused(mut refused: MessageReader<SoundBankRefused>, mut all: ResMut<Refusals>) {
    all.0.extend(refused.read().cloned());
}

/// Returns the banks that the game was told the engine refused since the last time this was asked.
/// One more frame runs first, so that the game has read every message.
fn refused(app: &mut App) -> Vec<SoundBankRefused> {
    app.update();
    std::mem::take(&mut app.world_mut().resource_mut::<Refusals>().0)
}

/// The banks that the game was told are ready, in the order in which it was told.
/// A message lives for two frames only, so a system of the test keeps what it reads.
#[derive(Resource, Default)]
struct Ready(Vec<AssetId<SoundBank>>);

fn note_ready(mut loaded: MessageReader<SoundBankLoaded>, mut ready: ResMut<Ready>) {
    ready.0.extend(loaded.read().map(|loaded| loaded.bank));
}

/// Returns the banks that the game was told are ready since the last time this was asked.
/// One more frame runs first, so that the game has read every message.
fn ready(app: &mut App) -> Vec<AssetId<SoundBank>> {
    app.update();
    std::mem::take(&mut app.world_mut().resource_mut::<Ready>().0)
}

fn app() -> App {
    app_in(Path::new("no-assets"))
}

/// A sound that never stops, as the bytes of a WAV file.
fn tone() -> Vec<u8> {
    arioso::encode_wav(&arioso::synth::engine_hum(RATE))
}

/// A bank with a looping event (`hum`), a short event (`click`), a bus (`world`) and a parameter (`revs`).
/// The parameter controls the gain of `hum`: 0 gives silence, and 1 gives the full sound.
fn bank() -> Bank {
    let heard_far = Attenuation {
        min_distance: 1.0,
        ..Attenuation::linear(1000.0)
    };
    Bank {
        sounds: vec![
            BankSound::new("tone", tone()),
            BankSound::new("tick", arioso::encode_wav(&arioso::synth::ui_click(RATE))),
        ],
        buses: vec![BankBus::new("world")],
        parameters: vec![BankParameter::new("revs", 1.0)],
        events: vec![
            BankEvent {
                bus: "world".to_owned(),
                looping: true,
                attenuation: Some(heard_far),
                ..BankEvent::new("hum", ["tone"])
            },
            BankEvent::new("click", ["tick"]),
        ],
        bindings: vec![BankBinding {
            parameter: "revs".to_owned(),
            target: BankTarget::EventGain("hum".to_owned()),
            curve: Curve::linear((0.0, 0.0), (1.0, 1.0)),
        }],
    }
}

/// Gives another name to the `hum` event of the bank, and to what the bank says about this event.
fn rename_hum(bank: &mut Bank, name: &str) {
    bank.events[0].name = name.to_owned();
    bank.bindings[0].target = BankTarget::EventGain(name.to_owned());
}

/// Adds the bank to the application as an asset, and runs frames until the engine has taken the bank or has refused it.
fn with_bank(app: &mut App, bank: Bank) -> Handle<SoundBank> {
    let handle = app
        .world_mut()
        .resource_mut::<Assets<SoundBank>>()
        .add(SoundBank::from(bank));
    load(app);
    handle
}

/// Runs frames until the engine has finished with every bank.
/// The engine takes a bank away from the main thread, so this is not done in one frame.
/// Returns how long the longest of these frames was.
fn load(app: &mut App) -> Duration {
    let mut longest = Duration::ZERO;
    for _ in 0..20_000 {
        let start = Instant::now();
        app.update();
        longest = longest.max(start.elapsed());
        if app.world().resource::<SoundBanks>().pending_count() == 0 {
            return longest;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the engine never finished with the banks");
}

/// How loud the left side and the right side of the engine are, over the next tenth of a second.
fn heard(app: &App) -> (f32, f32) {
    let mut sound = vec![0.0_f32; RATE as usize / 10 * 2];
    app.world().resource::<SoundEngine>().render(&mut sound);
    let loud = |side: usize| {
        let squares: f32 = sound.iter().skip(side).step_by(2).map(|s| s * s).sum();
        (squares / (sound.len() / 2) as f32).sqrt()
    };
    (loud(0), loud(1))
}

/// Lets the sound settle: the engine moves smoothly to a new place and to a new gain.
fn settle(app: &App) {
    for _ in 0..5 {
        heard(app);
    }
}

fn send<M: Message>(app: &mut App, message: M) {
    app.world_mut().write_message(message);
}

fn engine(app: &App) -> &SoundEngine {
    app.world().resource::<SoundEngine>()
}

#[test]
fn a_bank_is_in_the_engine_for_as_long_as_its_handle_exists() {
    let mut app = app();
    assert!(engine(&app).find_event("hum").is_none());
    let handle = with_bank(&mut app, bank());
    assert!(engine(&app).find_event("hum").is_some());
    assert!(engine(&app).find_bus("world").is_some());
    assert!(engine(&app).find_parameter("revs").is_some());
    assert!(app.world().resource::<SoundBanks>().is_loaded(&handle));
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 1);
    // The game is told that the bank is ready, with the bank that it is.
    assert_eq!(ready(&mut app), [handle.id()]);

    // When the handle is dropped, the bank leaves the engine.
    let id = handle.id();
    drop(handle);
    app.update();
    app.update();
    assert!(engine(&app).find_event("hum").is_none());
    assert!(!app.world().resource::<SoundBanks>().is_loaded(id));
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 0);
}

#[test]
fn a_bank_that_changes_is_loaded_again_with_the_banks_that_use_it() {
    let mut app = app();
    let first = with_bank(&mut app, bank());
    // A second bank plays into the bus of the first bank.
    let second = Bank {
        sounds: vec![BankSound::new("other", tone())],
        events: vec![BankEvent {
            bus: "world".to_owned(),
            ..BankEvent::new("other_hum", ["other"])
        }],
        ..Bank::default()
    };
    let second = with_bank(&mut app, second);
    assert!(engine(&app).find_event("other_hum").is_some());
    assert_eq!(ready(&mut app), [first.id(), second.id()]);

    // The first bank changes: its event has a new name.
    {
        let mut banks = app.world_mut().resource_mut::<Assets<SoundBank>>();
        let mut bank = banks.get_mut(&first).unwrap();
        rename_hum(bank.bank_mut(), "drone");
    }
    load(&mut app);
    assert!(engine(&app).find_event("hum").is_none());
    assert!(engine(&app).find_event("drone").is_some());
    // The second bank still has its event, and the event still has a bus to play into.
    assert!(engine(&app).find_event("other_hum").is_some());
    let banks = app.world().resource::<SoundBanks>();
    assert!(banks.is_loaded(&first) && banks.is_loaded(&second));
    // Both banks are said to be ready again, the first bank first.
    assert_eq!(ready(&mut app), [first.id(), second.id()]);
}

/// A bank that uses no name of another bank: an event that never stops (`music`), on a bus of the bank (`score`).
fn music_bank() -> Bank {
    Bank {
        sounds: vec![BankSound::new("song", tone())],
        buses: vec![BankBus::new("score")],
        events: vec![BankEvent {
            bus: "score".to_owned(),
            looping: true,
            ..BankEvent::new("music", ["song"])
        }],
        ..Bank::default()
    }
}

/// A bank with one event, `name`, that plays into the bus `bus` of another bank.
fn bank_on(name: &str, bus: &str) -> Bank {
    Bank {
        sounds: vec![BankSound::new(format!("{name}_sound"), tone())],
        events: vec![BankEvent {
            bus: bus.to_owned(),
            ..BankEvent::new(name, [format!("{name}_sound")])
        }],
        ..Bank::default()
    }
}

/// Changes a bank that the application has.
fn change(app: &mut App, bank: &Handle<SoundBank>, change: impl FnOnce(&mut Bank)) {
    let mut banks = app.world_mut().resource_mut::<Assets<SoundBank>>();
    let mut bank = banks.get_mut(bank).unwrap();
    change(bank.bank_mut());
}

/// Runs frames until the application knows that a handle was dropped, and the engine has finished with every bank.
fn after_a_bank_went(app: &mut App) {
    app.update();
    app.update();
    load(app);
}

#[test]
fn a_bank_that_changes_or_goes_does_not_disturb_the_banks_that_do_not_use_it() {
    let mut app = app();
    let first = with_bank(&mut app, bank());
    let music = with_bank(&mut app, music_bank());
    assert_eq!(ready(&mut app), [first.id(), music.id()]);
    send(&mut app, PlaySoundEvent::new("music"));
    app.update();
    let playing = engine(&app).find_event("music");
    assert!(playing.is_some());
    assert_eq!(engine(&app).active_voice_count(), 1);

    // The first bank changes.
    // The music was loaded after it, but the music uses none of its names.
    change(&mut app, &first, |bank| rename_hum(bank, "drone"));
    load(&mut app);
    assert!(engine(&app).find_event("drone").is_some());
    // The music is the same event as before, and it still plays.
    assert_eq!(engine(&app).find_event("music"), playing);
    assert_eq!(engine(&app).active_voice_count(), 1);
    // Only the first bank is said to be ready again.
    assert_eq!(ready(&mut app), [first.id()]);

    // The first bank goes away, and the music plays on.
    drop(first);
    after_a_bank_went(&mut app);
    assert!(engine(&app).find_event("drone").is_none());
    assert_eq!(engine(&app).find_event("music"), playing);
    assert_eq!(engine(&app).active_voice_count(), 1);
    assert!(ready(&mut app).is_empty());
    let (left, _) = heard(&app);
    assert!(left > 0.01, "{left}");
    assert!(app.world().resource::<SoundBanks>().is_loaded(&music));
}

#[test]
fn the_banks_that_rest_on_a_bank_go_again_with_it_one_after_the_other() {
    let mut app = app();
    let first = with_bank(&mut app, bank());
    let music = with_bank(&mut app, music_bank());
    // The second bank plays into a bus of the first bank.
    let second = with_bank(&mut app, bank_on("other_hum", "world"));
    // The third bank uses nothing of the first bank, but it has a parameter that controls an event of the second bank.
    let third = Bank {
        parameters: vec![BankParameter::new("mood", 1.0)],
        bindings: vec![BankBinding {
            parameter: "mood".to_owned(),
            target: BankTarget::EventGain("other_hum".to_owned()),
            curve: Curve::linear((0.0, 0.0), (1.0, 1.0)),
        }],
        ..Bank::default()
    };
    let third = with_bank(&mut app, third);
    assert_eq!(
        ready(&mut app),
        [first.id(), music.id(), second.id(), third.id()]
    );
    let playing = engine(&app).find_event("music");

    // The first bank changes: the second bank goes again because it rests on the first bank, and the third bank goes again because it rests on the second bank.
    change(&mut app, &first, |bank| rename_hum(bank, "drone"));
    load(&mut app);
    assert_eq!(ready(&mut app), [first.id(), second.id(), third.id()]);
    assert!(engine(&app).find_event("other_hum").is_some());
    assert!(engine(&app).find_parameter("mood").is_some());
    assert_eq!(engine(&app).find_event("music"), playing);

    // The second bank goes away.
    // The third bank goes out with it, and the engine then refuses the third bank, because nothing has the event that it names.
    drop(second);
    after_a_bank_went(&mut app);
    assert!(engine(&app).find_event("other_hum").is_none());
    assert!(engine(&app).find_parameter("mood").is_none());
    let banks = app.world().resource::<SoundBanks>();
    assert!(banks.is_loaded(&first) && banks.is_loaded(&music));
    assert!(banks.is_refused(&third) && !banks.is_loaded(&third));
    assert!(ready(&mut app).is_empty());
    assert_eq!(
        refused(&mut app),
        [SoundBankRefused {
            bank: third.id(),
            error: BankError::UnknownName("other_hum".to_owned())
        }]
    );
    assert_eq!(engine(&app).find_event("music"), playing);
}

#[test]
fn a_bank_that_was_refused_is_tried_again_when_what_it_needs_arrives() {
    let mut app = app();
    // The event of this bank plays into a bus that no bank has yet.
    let early = with_bank(&mut app, bank_on("other_hum", "world"));
    let banks = app.world().resource::<SoundBanks>();
    assert!(banks.is_refused(&early) && !banks.is_loaded(&early) && !banks.is_busy());
    assert_eq!(
        refused(&mut app),
        [SoundBankRefused {
            bank: early.id(),
            error: BankError::UnknownName("world".to_owned())
        }]
    );
    assert!(ready(&mut app).is_empty());

    // A bank that does not have the bus changes nothing for the first bank.
    let music = with_bank(&mut app, music_bank());
    assert!(app.world().resource::<SoundBanks>().is_refused(&early));
    assert_eq!(ready(&mut app), [music.id()]);
    assert!(refused(&mut app).is_empty());

    // The bank that has the bus arrives: the engine now takes the first bank, after this bank.
    let first = with_bank(&mut app, bank());
    let banks = app.world().resource::<SoundBanks>();
    assert!(banks.is_loaded(&early) && !banks.is_refused(&early));
    assert!(engine(&app).find_event("other_hum").is_some());
    assert_eq!(ready(&mut app), [first.id(), early.id()]);
    assert!(refused(&mut app).is_empty());
}

#[test]
fn a_bank_that_changes_can_use_the_names_of_a_bank_that_was_loaded_after_it() {
    let mut app = app();
    let first = with_bank(&mut app, bank());
    let music = with_bank(&mut app, music_bank());
    assert_eq!(ready(&mut app), [first.id(), music.id()]);

    // The first bank changes, and its short event now plays into the bus of the music.
    change(&mut app, &first, |bank| {
        bank.events[1].bus = "score".to_owned()
    });
    load(&mut app);
    assert!(app.world().resource::<SoundBanks>().is_loaded(&first));
    assert_eq!(ready(&mut app), [first.id()]);
    assert!(refused(&mut app).is_empty());

    // Now the first bank rests on the music.
    // So when the music changes, the first bank goes again after it.
    change(&mut app, &music, |bank| {
        bank.events[0].name = "theme".to_owned()
    });
    load(&mut app);
    assert_eq!(ready(&mut app), [music.id(), first.id()]);
    assert!(refused(&mut app).is_empty());
    assert!(engine(&app).find_event("theme").is_some());
    assert!(engine(&app).find_event("click").is_some());
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 2);
}

#[test]
fn a_bank_that_changes_waits_for_the_bank_whose_name_it_now_uses() {
    let mut app = app();
    // This bank plays into the master, so it needs no other bank.
    let lone = with_bank(&mut app, bank_on("lone", ""));
    assert_eq!(ready(&mut app), [lone.id()]);
    // In one frame: two banks arrive, and the first bank changes to play into the bus of the last one.
    // The engine has not taken that bank yet, because it is at work on the large bank before it.
    let mut banks = app.world_mut().resource_mut::<Assets<SoundBank>>();
    let large = banks.add(SoundBank::from(large_bank()));
    let music = banks.add(SoundBank::from(music_bank()));
    change(&mut app, &lone, |bank| {
        bank.events[0].bus = "score".to_owned()
    });
    load(&mut app);
    // The bank that changed is taken last, when the bus exists.
    assert_eq!(ready(&mut app), [large.id(), music.id(), lone.id()]);
    assert!(refused(&mut app).is_empty());
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 3);
}

#[test]
fn a_refused_bank_is_tried_again_when_the_name_that_it_also_gives_is_free() {
    let mut app = app();
    let first = with_bank(&mut app, bank());
    // This bank gives to its event the name of an event of the first bank.
    let same = Bank {
        sounds: vec![BankSound::new("other", tone())],
        events: vec![BankEvent::new("click", ["other"])],
        ..Bank::default()
    };
    let same = with_bank(&mut app, same);
    assert_eq!(
        refused(&mut app),
        [SoundBankRefused {
            bank: same.id(),
            error: BankError::DuplicateName("click".to_owned())
        }]
    );
    // The first bank goes away, so the name is free.
    drop(first);
    after_a_bank_went(&mut app);
    assert!(app.world().resource::<SoundBanks>().is_loaded(&same));
    assert!(engine(&app).find_event("click").is_some());
    assert!(engine(&app).find_event("hum").is_none());
    assert!(refused(&mut app).is_empty());
}

/// A bank like [`bank`], with one more sound that is long enough for the engine to need some time for it.
fn large_bank() -> Bank {
    let long = arioso::Clip {
        samples: (0..5_000_000)
            .map(|at| (at as f32 * 0.05).sin() * 0.5)
            .collect(),
        sample_rate: RATE,
        channels: 1,
    };
    let mut bank = bank();
    bank.sounds
        .push(BankSound::new("long", arioso::encode_wav(&long)));
    bank
}

/// Tells whether the tasks of Bevy run on other threads than this one.
/// They do when Bevy is built with its `multi_threaded` feature.
fn tasks_have_their_own_threads(app: &mut App) -> bool {
    use bevy::tasks::AsyncComputeTaskPool;
    use bevy::tasks::futures::check_ready;
    let mut probe = AsyncComputeTaskPool::get().spawn(async { std::thread::current().id() });
    loop {
        app.update();
        if let Some(thread) = check_ready(&mut probe) {
            return thread != std::thread::current().id();
        }
    }
}

#[test]
fn the_game_does_not_wait_while_the_engine_takes_a_bank() {
    let mut app = app();
    app.update();
    let large = large_bank();
    let start = Instant::now();
    let handle = app
        .world_mut()
        .resource_mut::<Assets<SoundBank>>()
        .add(SoundBank::from(large));
    // After one frame, the engine is at work on the bank, and the bank is not there yet.
    app.update();
    let first = start.elapsed();
    assert_eq!(app.world().resource::<SoundBanks>().pending_count(), 1);
    assert!(!app.world().resource::<SoundBanks>().is_loaded(&handle));
    let longest = load(&mut app).max(first);
    let whole = start.elapsed();
    assert!(app.world().resource::<SoundBanks>().is_loaded(&handle));
    assert!(engine(&app).find_event("hum").is_some());
    if tasks_have_their_own_threads(&mut app) {
        // No frame is as long as the work of the engine: the frames go on while the engine works.
        assert!(longest < whole / 3, "{longest:?} of {whole:?}");
    } else {
        eprintln!("the tasks run on the main thread in this build: the frames are not timed");
    }
}

#[test]
fn a_bank_that_changes_or_goes_while_the_engine_takes_it_is_not_left_in_the_engine() {
    let mut app = app();
    let handle = app
        .world_mut()
        .resource_mut::<Assets<SoundBank>>()
        .add(SoundBank::from(large_bank()));
    app.update();
    assert_eq!(app.world().resource::<SoundBanks>().pending_count(), 1);
    // The bank changes while the engine is at work on it.
    {
        let mut banks = app.world_mut().resource_mut::<Assets<SoundBank>>();
        let mut bank = banks.get_mut(&handle).unwrap();
        rename_hum(bank.bank_mut(), "drone");
    }
    let start = Instant::now();
    load(&mut app);
    // The engine worked on the bank two times in this time: as it was, and as it is now.
    let twice = start.elapsed();
    // The engine has the bank as it is now, and nothing of the bank as it was.
    assert!(engine(&app).find_event("drone").is_some());
    assert!(engine(&app).find_event("hum").is_none());
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 1);
    // The game is told one time that the bank is ready, and not for the bank as it was.
    assert_eq!(ready(&mut app), [handle.id()]);

    // The bank changes again, and then it goes away while the engine is at work on it.
    {
        let mut banks = app.world_mut().resource_mut::<Assets<SoundBank>>();
        let mut bank = banks.get_mut(&handle).unwrap();
        rename_hum(bank.bank_mut(), "whirr");
    }
    app.update();
    assert_eq!(app.world().resource::<SoundBanks>().pending_count(), 1);
    drop(handle);
    for _ in 0..3 {
        app.update();
    }
    // The plugin no longer waits for this bank, but the engine may not have finished.
    assert_eq!(app.world().resource::<SoundBanks>().pending_count(), 0);
    // When the engine has finished, the plugin removes what the engine took.
    // The frames go on for longer than the engine needs for the bank, so the engine has finished at the end.
    let start = Instant::now();
    while start.elapsed() < twice * 2 + Duration::from_millis(200) {
        app.update();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!app.world().resource::<SoundBanks>().is_busy());
    assert!(engine(&app).find_event("drone").is_none());
    assert!(engine(&app).find_event("whirr").is_none());
    assert!(engine(&app).find_bus("world").is_none());
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 0);
}

#[test]
fn a_bank_that_the_engine_refuses_is_not_loaded_and_the_game_goes_on() {
    let mut app = app();
    // The event plays a sound that the bank does not have.
    let wrong = Bank {
        events: vec![BankEvent::new("ghost", ["nothing"])],
        ..Bank::default()
    };
    let wrong = with_bank(&mut app, wrong);
    assert!(!app.world().resource::<SoundBanks>().is_loaded(&wrong));
    assert!(engine(&app).find_event("ghost").is_none());
    // A good bank after it is loaded as usual.
    let good = with_bank(&mut app, bank());
    assert!(app.world().resource::<SoundBanks>().is_loaded(&good));
}

/// The same sound as [`tone`], as the bytes of a WAV file with 24 bits for each sample.
fn tone_of_24_bits() -> Vec<u8> {
    let clip = arioso::synth::engine_hum(RATE);
    let mut samples = Vec::new();
    for sample in &clip.samples {
        let level = (sample.clamp(-1.0, 1.0) * 8_388_607.0) as i32;
        samples.extend_from_slice(&level.to_le_bytes()[..3]);
    }
    let block = clip.channels * 3;
    let mut file = Vec::new();
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    // The format tag of PCM.
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&clip.channels.to_le_bytes());
    file.extend_from_slice(&clip.sample_rate.to_le_bytes());
    file.extend_from_slice(&(clip.sample_rate * block as u32).to_le_bytes());
    file.extend_from_slice(&block.to_le_bytes());
    file.extend_from_slice(&24u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    file.extend_from_slice(&samples);
    file
}

#[test]
fn a_bank_can_hold_a_sound_with_more_than_16_bits() {
    // The engine reads such a file from version 0.0.2 of `arioso`.
    let mut app = app();
    let mut bank = bank();
    bank.sounds[0] = BankSound::new("tone", tone_of_24_bits());
    let handle = with_bank(&mut app, bank);
    assert!(app.world().resource::<SoundBanks>().is_loaded(&handle));

    // The sound is as loud as the same sound with 16 bits.
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);
    let (with_24_bits, _) = heard(&app);

    let mut other = self::app();
    let _bank = with_bank(&mut other, self::bank());
    send(&mut other, PlaySoundEvent::new("hum"));
    other.update();
    settle(&other);
    let (with_16_bits, _) = heard(&other);
    assert!(
        with_24_bits > 0.01 && (with_24_bits - with_16_bits).abs() < with_16_bits * 0.01,
        "{with_24_bits} {with_16_bits}"
    );
}

#[test]
fn an_event_is_heard_from_the_side_where_its_entity_is() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    app.world_mut().spawn((Transform::default(), SoundListener));
    // The listener faces -Z, so +X is on its right.
    let thing = app
        .world_mut()
        .spawn((Transform::from_xyz(5.0, 0.0, 0.0), SoundEmitter::default()))
        .id();
    // The event is asked for in the same frame as the entity is made.
    send(&mut app, PlaySoundEvent::on("hum", thing));
    app.update();
    assert_eq!(engine(&app).active_voice_count(), 1);
    settle(&app);
    let (left, right) = heard(&app);
    assert!(right > 0.01 && right > left * 3.0, "{left} {right}");

    // The sound follows the entity to the other side.
    app.world_mut()
        .entity_mut(thing)
        .insert(Transform::from_xyz(-5.0, 0.0, 0.0));
    app.update();
    settle(&app);
    let (left, right) = heard(&app);
    assert!(left > 0.01 && left > right * 3.0, "{left} {right}");

    // When the listener turns round, the entity is on its right again.
    let mut listeners = app
        .world_mut()
        .query_filtered::<&mut Transform, With<SoundListener>>();
    let mut listener = listeners.single_mut(app.world_mut()).unwrap();
    listener.rotate_y(std::f32::consts::PI);
    app.update();
    settle(&app);
    let (left, right) = heard(&app);
    assert!(right > 0.01 && right > left * 3.0, "{left} {right}");
}

#[test]
fn an_event_is_played_with_no_place_at_a_place_or_where_an_entity_is() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    app.world_mut().spawn((Transform::default(), SoundListener));

    // With no place, the sound is the same in both ears.
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);
    let (left, right) = heard(&app);
    assert!(
        left > 0.01 && (left - right).abs() < left * 0.05,
        "{left} {right}"
    );
    send(&mut app, StopSoundEvent::new("hum"));
    app.update();
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 0);

    // At a place on the left.
    send(
        &mut app,
        PlaySoundEvent::at("hum", Vec3::new(-5.0, 0.0, 0.0)),
    );
    app.update();
    settle(&app);
    let (left, right) = heard(&app);
    assert!(left > right * 3.0, "{left} {right}");
    send(&mut app, StopSoundEvent::over("hum", 0.05));
    app.update();
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 0);

    // On an entity that is not an emitter: at the place where the entity is.
    let stone = app
        .world_mut()
        .spawn(Transform::from_xyz(5.0, 0.0, 0.0))
        .id();
    app.update();
    send(&mut app, PlaySoundEvent::on("hum", stone));
    app.update();
    settle(&app);
    let (left, right) = heard(&app);
    assert!(right > left * 3.0, "{left} {right}");
    // The sound stays there when the entity moves, because the entity is not an emitter.
    app.world_mut()
        .entity_mut(stone)
        .insert(Transform::from_xyz(-5.0, 0.0, 0.0));
    app.update();
    settle(&app);
    let (left, right) = heard(&app);
    assert!(right > left * 3.0, "{left} {right}");
}

#[test]
fn the_sounds_of_an_entity_stop_when_the_entity_goes_unless_it_says_otherwise() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    let stops = app.world_mut().spawn(SoundEmitter::default()).id();
    let goes_on = app
        .world_mut()
        .spawn(SoundEmitter {
            stops_when_removed: false,
            ..default()
        })
        .id();
    send(&mut app, PlaySoundEvent::on("hum", stops));
    send(&mut app, PlaySoundEvent::on("hum", goes_on));
    app.update();
    assert_eq!(engine(&app).active_voice_count(), 2);
    let emitter = app.world().get::<EmitterLink>(stops).unwrap().id();
    assert!(emitter.is_some());

    app.world_mut().despawn(stops);
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 1);
    app.world_mut().despawn(goes_on);
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 1);

    // An entity that only stops being an emitter stops its sounds too, and it can be an emitter again.
    let thing = app.world_mut().spawn(SoundEmitter::default()).id();
    send(&mut app, PlaySoundEvent::on("click", thing));
    app.update();
    let before = app.world().get::<EmitterLink>(thing).unwrap().id();
    app.world_mut().entity_mut(thing).remove::<SoundEmitter>();
    assert_eq!(app.world().get::<EmitterLink>(thing).unwrap().id(), None);
    app.world_mut()
        .entity_mut(thing)
        .insert(SoundEmitter::default());
    app.update();
    let after = app.world().get::<EmitterLink>(thing).unwrap().id();
    assert!(after.is_some() && after != before);

    // The sounds of an entity also stop when the game asks for it.
    let last = app.world_mut().spawn(SoundEmitter::default()).id();
    send(&mut app, PlaySoundEvent::on("hum", last));
    app.update();
    settle(&app);
    let playing = engine(&app).active_voice_count();
    send(&mut app, StopSoundEmitter { emitter: last });
    app.update();
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), playing - 1);
}

#[test]
fn a_parameter_is_set_by_its_name_for_the_game_or_for_one_entity() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    app.world_mut().spawn((Transform::default(), SoundListener));
    let near = Transform::from_xyz(0.0, 0.0, -2.0);
    let car = app.world_mut().spawn((near, SoundEmitter::default())).id();
    send(&mut app, PlaySoundEvent::on("hum", car));
    app.update();
    settle(&app);
    let (full, _) = heard(&app);
    assert!(full > 0.01, "{full}");

    // For the whole game: the parameter at 0 gives silence.
    send(&mut app, SetSoundParameter::new("revs", 0.0));
    app.update();
    settle(&app);
    let (silent, _) = heard(&app);
    assert!(silent < full * 0.01, "{silent} {full}");
    let revs = engine(&app).find_parameter("revs").unwrap();
    assert_eq!(engine(&app).parameter(revs), Some(0.0));

    // For the car alone: the car has its own value, and the value of the game stays.
    send(&mut app, SetSoundParameter::on("revs", 1.0, car));
    app.update();
    settle(&app);
    let (own, _) = heard(&app);
    assert!(own > full * 0.9, "{own} {full}");
    assert_eq!(engine(&app).parameter(revs), Some(0.0));

    // The resource does the same by name, at once.
    assert!(engine(&app).set_parameter_named("revs", 0.5));
    assert_eq!(engine(&app).parameter(revs), Some(0.5));
    assert!(!engine(&app).set_parameter_named("no such parameter", 0.5));
}

#[test]
fn an_entity_that_is_hidden_is_heard_less() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    app.world_mut().spawn((Transform::default(), SoundListener));
    let near = Transform::from_xyz(0.0, 0.0, -2.0);
    let thing = app.world_mut().spawn((near, SoundEmitter::default())).id();
    send(&mut app, PlaySoundEvent::on("hum", thing));
    app.update();
    settle(&app);
    let (open, _) = heard(&app);

    app.world_mut()
        .get_mut::<SoundEmitter>(thing)
        .unwrap()
        .occlusion = 1.0;
    app.update();
    settle(&app);
    let (hidden, _) = heard(&app);
    assert!(hidden < open * 0.5, "{hidden} {open}");

    app.world_mut()
        .get_mut::<SoundEmitter>(thing)
        .unwrap()
        .occlusion = 0.0;
    app.update();
    settle(&app);
    let (again, _) = heard(&app);
    assert!(again > open * 0.9, "{again} {open}");
}

#[test]
fn an_editor_finds_the_components_and_changes_their_fields_without_knowing_their_types() {
    use bevy::ecs::reflect::{AppTypeRegistry, ReflectComponent};
    use bevy::reflect::{ReflectMut, std_traits::ReflectDefault};

    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    app.world_mut().spawn((Transform::default(), SoundListener));
    let near = Transform::from_xyz(0.0, 0.0, -2.0);
    let thing = app.world_mut().spawn(near).id();

    // The components are known by the name of the crate, and not by the file that they are in.
    let registry = app.world().resource::<AppTypeRegistry>().clone();
    for path in [
        "bevy_arioso::SoundListener",
        "bevy_arioso::SoundEmitter",
        "bevy_arioso::SoundVelocity",
    ] {
        let registry = registry.read();
        let found = registry.get_with_type_path(path);
        let found = found.unwrap_or_else(|| panic!("{path} is not known"));
        assert!(found.data::<ReflectComponent>().is_some(), "{path}");
        assert!(found.data::<ReflectDefault>().is_some(), "{path}");
    }

    // The editor gives an emitter to the entity: the usual emitter, made from the name of its type.
    {
        let registry = registry.read();
        let found = registry
            .get_with_type_path("bevy_arioso::SoundEmitter")
            .unwrap();
        let usual = found.data::<ReflectDefault>().unwrap().default();
        let as_component = found.data::<ReflectComponent>().unwrap();
        let mut entity = app.world_mut().entity_mut(thing);
        as_component.insert(&mut entity, usual.as_partial_reflect(), &registry);
    }
    assert_eq!(
        app.world().get::<SoundEmitter>(thing),
        Some(&SoundEmitter::default())
    );
    send(&mut app, PlaySoundEvent::on("hum", thing));
    app.update();
    settle(&app);
    let (open, _) = heard(&app);
    assert!(open > 0.01, "{open}");

    // The editor changes a field by its name, and the engine is told as for any other change.
    {
        let registry = registry.read();
        let found = registry
            .get_with_type_path("bevy_arioso::SoundEmitter")
            .unwrap();
        let as_component = found.data::<ReflectComponent>().unwrap();
        let entity = app.world_mut().entity_mut(thing);
        let mut emitter = as_component.reflect_mut(entity).unwrap();
        let ReflectMut::Struct(fields) = emitter.reflect_mut() else {
            panic!("an emitter has fields with names");
        };
        let occlusion = fields.field_mut("occlusion").unwrap();
        *occlusion.try_downcast_mut::<f32>().unwrap() = 1.0;
    }
    app.update();
    settle(&app);
    let (hidden, _) = heard(&app);
    assert!(hidden < open * 0.5, "{hidden} {open}");
}

/// How many times the sound of the engine goes through zero on the left side, over the next half second.
/// A sound that is heard higher goes through zero more often.
fn crossings(app: &App) -> usize {
    let mut sound = vec![0.0_f32; RATE as usize];
    engine(app).render(&mut sound);
    let left: Vec<f32> = sound.iter().step_by(2).copied().collect();
    left.windows(2)
        .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
        .count()
}

#[test]
fn a_thing_that_comes_nearer_is_heard_higher() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    let ears = app
        .world_mut()
        .spawn((Transform::default(), SoundListener))
        .id();
    let far = Transform::from_xyz(0.0, 0.0, -50.0);
    let thing = app.world_mut().spawn((far, SoundEmitter::default())).id();
    send(&mut app, PlaySoundEvent::on("hum", thing));
    app.update();
    settle(&app);
    let still = crossings(&app);
    assert!(still > 20, "{still}");

    // The thing says that it comes towards the listener (+Z), at a part of the speed of sound.
    let fast = 100.0;
    app.world_mut()
        .entity_mut(thing)
        .insert(SoundVelocity(Vec3::new(0.0, 0.0, fast)));
    app.update();
    settle(&app);
    let coming = crossings(&app);
    assert!(coming as f32 > still as f32 * 1.2, "{coming} {still}");
    // And it goes away.
    app.world_mut()
        .entity_mut(thing)
        .insert(SoundVelocity(Vec3::new(0.0, 0.0, -fast)));
    app.update();
    settle(&app);
    let going = crossings(&app);
    assert!((going as f32) < still as f32 * 0.9, "{going} {still}");

    // The same is true when the listener is the one that moves towards the thing (-Z).
    app.world_mut()
        .entity_mut(thing)
        .insert(SoundVelocity(Vec3::ZERO));
    app.world_mut()
        .entity_mut(ears)
        .insert(SoundVelocity(Vec3::new(0.0, 0.0, -fast)));
    app.update();
    settle(&app);
    let nearing = crossings(&app);
    assert!(nearing as f32 > still as f32 * 1.2, "{nearing} {still}");

    // With no velocity given, the plugin takes the movement of the entity, smoothed over a tenth of a second.
    // The listener goes 2 units towards the thing at each frame: 100 units per second.
    app.world_mut().entity_mut(ears).remove::<SoundVelocity>();
    app.update();
    settle(&app);
    let mut heard_moving = 0;
    for step in 1..=10 {
        let place = Transform::from_xyz(0.0, 0.0, -2.0 * step as f32);
        app.world_mut().entity_mut(ears).insert(place);
        app.update();
        if step > 5 {
            // A tenth of a second of sound for each of the last frames.
            let mut sound = vec![0.0_f32; RATE as usize / 10 * 2];
            engine(&app).render(&mut sound);
            let left: Vec<f32> = sound.iter().step_by(2).copied().collect();
            heard_moving += left
                .windows(2)
                .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
                .count();
        } else {
            heard(&app);
        }
    }
    assert!(
        heard_moving as f32 > still as f32 * 1.2,
        "{heard_moving} {still}"
    );

    // Then the listener is put 60 units further in one frame, as a camera that cuts to another view is.
    // Such a jump is not a movement: the thing is heard as a listener that does not move hears it.
    let cut = Transform::from_xyz(0.0, 0.0, -80.0);
    app.world_mut().entity_mut(ears).insert(cut);
    app.update();
    settle(&app);
    let after_the_cut = crossings(&app);
    let apart = (after_the_cut as f32 / still as f32 - 1.0).abs();
    assert!(apart < 0.02, "{after_the_cut} {still}");
}

#[test]
fn a_name_that_no_bank_has_does_nothing() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    let nobody = app.world_mut().spawn_empty().id();
    send(&mut app, PlaySoundEvent::new("no such event"));
    send(&mut app, PlaySoundEvent::on("hum", nobody));
    send(&mut app, StopSoundEvent::new("no such event"));
    send(&mut app, StopSoundEmitter { emitter: nobody });
    send(&mut app, SetSoundParameter::new("no such parameter", 1.0));
    send(&mut app, SetSoundParameter::on("revs", 1.0, nobody));
    app.update();
    assert_eq!(engine(&app).active_voice_count(), 0);
    assert!(engine(&app).play("no such event").is_none());
    // The resource plays by name at once, with no message.
    assert!(engine(&app).play("click").is_some());
    assert!(engine(&app).play_at("click", Vec3::X).is_some());
    assert_eq!(engine(&app).active_voice_count(), 2);
}

/// Adds the bank to the application as an asset, and does not wait for the engine to take it.
fn give(app: &mut App, bank: Bank) -> Handle<SoundBank> {
    app.world_mut()
        .resource_mut::<Assets<SoundBank>>()
        .add(SoundBank::from(bank))
}

/// A bank for the tests of what a game asks for too early.
/// It has an event that never stops (`drone`), a short event (`blip`), and a parameter (`mood`) that starts at 1.
/// The engine takes one bank at a time, so a test gives this bank after another bank.
/// The names of this bank are then not in the engine in the frame in which the test gives the banks, whatever the time that the engine needs.
fn late_bank() -> Bank {
    Bank {
        sounds: vec![
            BankSound::new("drone_sound", tone()),
            BankSound::new(
                "blip_sound",
                arioso::encode_wav(&arioso::synth::ui_click(RATE)),
            ),
        ],
        parameters: vec![BankParameter::new("mood", 1.0)],
        events: vec![
            BankEvent {
                looping: true,
                ..BankEvent::new("drone", ["drone_sound"])
            },
            BankEvent::new("blip", ["blip_sound"]),
        ],
        ..Bank::default()
    }
}

/// The value that the engine has for the `mood` parameter of [`late_bank`].
fn mood(app: &App) -> Option<f32> {
    let mood = engine(app).find_parameter("mood")?;
    engine(app).parameter(mood)
}

/// Tells whether the engine is still taking banks, and does not have the names of [`late_bank`].
fn is_too_early(app: &App) -> bool {
    app.world().resource::<SoundBanks>().is_busy() && engine(app).find_event("drone").is_none()
}

#[test]
fn what_the_game_asks_for_too_early_is_lost_unless_the_game_says_otherwise() {
    let mut app = app();
    assert_eq!(
        *app.world().resource::<EarlyMessages>(),
        EarlyMessages::Lose
    );
    let _first = give(&mut app, bank());
    let _late = give(&mut app, late_bank());
    send(&mut app, PlaySoundEvent::new("drone").waiting());
    send(&mut app, PlaySoundEvent::new("blip"));
    send(&mut app, SetSoundParameter::new("mood", 0.25));
    app.update();
    assert!(is_too_early(&app));
    load(&mut app);
    app.update();
    // Nothing plays, and the parameter has the value that its bank gives it.
    assert!(engine(&app).find_event("drone").is_some());
    assert_eq!(engine(&app).active_voice_count(), 0);
    assert_eq!(mood(&app), Some(1.0));

    // The plugin of a game does what the game says.
    let mut other = App::new();
    other.add_plugins((
        MinimalPlugins,
        AriosoPlugin {
            output: Output::Offline(RATE),
            early: EarlyMessages::KeepSome,
            ..default()
        },
    ));
    assert_eq!(
        *other.world().resource::<EarlyMessages>(),
        EarlyMessages::KeepSome
    );
}

#[test]
fn everything_that_the_game_asks_for_too_early_can_be_kept_for_when_the_bank_arrives() {
    let mut app = app();
    app.insert_resource(EarlyMessages::KeepAll);
    app.world_mut().spawn((Transform::default(), SoundListener));
    let near = Transform::from_xyz(0.0, 0.0, -2.0);
    let car = app.world_mut().spawn((near, SoundEmitter::default())).id();
    let ghost = app.world_mut().spawn((near, SoundEmitter::default())).id();
    let _first = give(&mut app, bank());
    let _late = give(&mut app, late_bank());
    send(&mut app, PlaySoundEvent::new("blip"));
    send(&mut app, PlaySoundEvent::on("drone", car));
    send(&mut app, PlaySoundEvent::on("drone", ghost));
    send(&mut app, PlaySoundEvent::new("no such event"));
    // Of the values of a parameter, the last one counts.
    send(&mut app, SetSoundParameter::new("mood", 0.9));
    send(&mut app, SetSoundParameter::new("mood", 0.25));
    send(&mut app, SetSoundParameter::new("no such parameter", 3.0));
    app.update();
    assert!(is_too_early(&app));
    assert_eq!(engine(&app).active_voice_count(), 0);
    // An entity goes away while its sound waits.
    app.world_mut().despawn(ghost);

    load(&mut app);
    // The blip and the drone of the car play, and the parameter has the last value that the game asked for.
    // The drone of the entity that went away does not play, and neither does the event that no bank has.
    assert_eq!(engine(&app).active_voice_count(), 2);
    assert_eq!(mood(&app), Some(0.25));
    settle(&app);
    let (loud, _) = heard(&app);
    assert!(loud > 0.001, "{loud}");
    // Each thing is done one time: nothing more plays in the next frames, and nothing more when another bank arrives.
    let drone = engine(&app).find_event("drone").unwrap();
    engine(&app).stop_event(drone);
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 0);
    app.update();
    app.update();
    let _music = with_bank(&mut app, music_bank());
    assert_eq!(engine(&app).active_voice_count(), 0);
    assert_eq!(mood(&app), Some(0.25));

    // The engine has every bank now, so a name that it does not have is a mistake, and not something that is early.
    // What the game asks with such a name is lost, even if a bank with this name arrives later.
    assert!(!app.world().resource::<SoundBanks>().is_busy());
    send(&mut app, PlaySoundEvent::new("wings"));
    send(&mut app, SetSoundParameter::new("heat", 0.5));
    app.update();
    let mut later = bank_on("wings", "world");
    later.events[0].looping = true;
    later.parameters.push(BankParameter::new("heat", 1.0));
    let later = with_bank(&mut app, later);
    app.update();
    assert!(engine(&app).find_event("wings").is_some());
    assert_eq!(engine(&app).active_voice_count(), 0);
    let heat = engine(&app).find_parameter("heat").unwrap();
    assert_eq!(engine(&app).parameter(heat), Some(1.0));
    drop(later);
    after_a_bank_went(&mut app);

    // Then the game says that nothing is kept, and it is so for the next banks.
    app.insert_resource(EarlyMessages::Lose);
    let _before = give(&mut app, bank_on("steps", "world"));
    let _after = give(&mut app, bank_on("wings", "world"));
    send(&mut app, PlaySoundEvent::new("wings"));
    app.update();
    assert!(engine(&app).find_event("wings").is_none());
    load(&mut app);
    app.update();
    assert!(engine(&app).find_event("wings").is_some());
    assert_eq!(engine(&app).active_voice_count(), 0);
}

#[test]
fn the_game_can_say_which_sounds_wait_for_their_bank() {
    let mut app = app();
    app.insert_resource(EarlyMessages::KeepSome);
    let _first = give(&mut app, bank());
    let _late = give(&mut app, late_bank());
    // The drone can wait, and the blip cannot.
    send(&mut app, PlaySoundEvent::new("drone").waiting());
    send(&mut app, PlaySoundEvent::new("blip"));
    send(&mut app, SetSoundParameter::new("mood", 0.25));
    app.update();
    assert!(is_too_early(&app));
    assert_eq!(engine(&app).active_voice_count(), 0);
    load(&mut app);
    assert_eq!(engine(&app).active_voice_count(), 1);
    let drone = engine(&app).find_event("drone").unwrap();
    engine(&app).stop_event(drone);
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 0);
    // The value of a parameter is always kept.
    assert_eq!(mood(&app), Some(0.25));
    // A sound that says that it can wait is lost when the engine has every bank and none of them has its name.
    // The sound does not play when a bank with this name arrives later.
    send(&mut app, PlaySoundEvent::new("music").waiting());
    app.update();
    let _music = with_bank(&mut app, music_bank());
    app.update();
    assert!(engine(&app).find_event("music").is_some());
    assert_eq!(engine(&app).active_voice_count(), 0);
}

#[test]
fn a_sound_that_is_stopped_while_it_waits_for_its_bank_does_not_start() {
    for stop_the_entity in [false, true] {
        let mut app = app();
        app.insert_resource(EarlyMessages::KeepAll);
        app.world_mut().spawn((Transform::default(), SoundListener));
        let near = Transform::from_xyz(0.0, 0.0, -2.0);
        let car = app.world_mut().spawn((near, SoundEmitter::default())).id();
        // The engine takes one bank at a time, so the third bank is not there in the two frames that follow.
        let _first = give(&mut app, bank());
        let _second = give(&mut app, music_bank());
        let _late = give(&mut app, late_bank());
        send(&mut app, PlaySoundEvent::new("drone"));
        send(&mut app, PlaySoundEvent::on("drone", car));
        app.update();
        if stop_the_entity {
            // The sounds of the car are stopped: the drone on the car does not start, and the other drone does.
            send(&mut app, StopSoundEmitter { emitter: car });
        } else {
            // The event is stopped: no drone starts.
            send(&mut app, StopSoundEvent::new("drone"));
        }
        app.update();
        assert!(is_too_early(&app));
        load(&mut app);
        app.update();
        assert!(engine(&app).find_event("drone").is_some());
        let playing = usize::from(stop_the_entity);
        assert_eq!(
            engine(&app).active_voice_count(),
            playing,
            "{stop_the_entity}"
        );
    }
}

/// A new folder for the files of one test.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("sounds")).unwrap();
    folder
}

/// Runs frames until the asset server has finished with the asset, and tells whether the asset is loaded.
fn wait_for(app: &mut App, bank: &Handle<SoundBank>) -> bool {
    for _ in 0..2000 {
        app.update();
        match app.world().resource::<AssetServer>().load_state(bank) {
            LoadState::Loaded => {
                // Then the engine takes the bank.
                load(app);
                return true;
            }
            LoadState::Failed(_) => return false,
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    panic!("the asset server never finished");
}

const DESCRIPTION: &str = r#"Bank(
    sounds: [Sound(name: "tone", file: "sounds/tone.wav")],
    events: [Event(name: "hum", sounds: ["tone"], looping: true)],
)"#;

#[test]
fn a_description_is_loaded_from_a_file_with_the_sound_files_that_it_names() {
    let folder = folder("description");
    std::fs::write(folder.join("sounds/tone.wav"), tone()).unwrap();
    std::fs::write(folder.join("game.bank.ron"), DESCRIPTION).unwrap();
    let mut app = app_in(&folder);
    let bank: Handle<SoundBank> = app.world().resource::<AssetServer>().load("game.bank.ron");
    assert!(wait_for(&mut app, &bank));
    assert!(engine(&app).find_event("hum").is_some());
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    let (left, _) = heard(&app);
    assert!(left > 0.01, "{left}");

    // The file changes, and the game loads it again: the engine has the new bank.
    std::fs::write(
        folder.join("game.bank.ron"),
        DESCRIPTION.replace("\"hum\"", "\"drone\""),
    )
    .unwrap();
    app.world()
        .resource::<AssetServer>()
        .reload("game.bank.ron");
    for _ in 0..2000 {
        app.update();
        if engine(&app).find_event("drone").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(engine(&app).find_event("drone").is_some());
    assert!(engine(&app).find_event("hum").is_none());
}

#[test]
fn a_made_bank_is_loaded_from_a_file() {
    let folder = folder("made");
    std::fs::write(folder.join("game.bank"), bank().to_bytes()).unwrap();
    let mut app = app_in(&folder);
    let bank: Handle<SoundBank> = app.world().resource::<AssetServer>().load("game.bank");
    assert!(wait_for(&mut app, &bank));
    assert!(engine(&app).find_event("hum").is_some());
    assert!(engine(&app).find_event("click").is_some());
}

#[test]
fn a_file_that_is_wrong_is_not_loaded() {
    let folder = folder("wrong");
    // A description with a mistake.
    std::fs::write(folder.join("mistake.bank.ron"), "Bank(sounds: 3)").unwrap();
    // A description that names a sound file that is not there.
    std::fs::write(folder.join("missing.bank.ron"), DESCRIPTION).unwrap();
    // A made bank that is cut short.
    let cut = bank().to_bytes();
    std::fs::write(folder.join("cut.bank"), &cut[..cut.len() / 2]).unwrap();
    let mut app = app_in(&folder);
    for file in ["mistake.bank.ron", "missing.bank.ron", "cut.bank"] {
        let bank: Handle<SoundBank> = app.world().resource::<AssetServer>().load(file);
        assert!(!wait_for(&mut app, &bank), "{file}");
    }
    assert_eq!(app.world().resource::<SoundBanks>().loaded_count(), 0);
}

#[test]
fn a_tool_reaches_the_engine_only_when_the_game_says_so() {
    assert_eq!(engine(&app()).studio_address(), None);

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AriosoPlugin {
            output: Output::Offline(RATE),
            // Port 0: the system gives a free port, on this machine only.
            studio: StudioLink::Tune("127.0.0.1:0".to_owned()),
            ..default()
        },
    ));
    let address = engine(&app).studio_address().expect("the engine is served");
    assert!(address.ip().is_loopback());
    let tool = arioso::ProfileClient::connect(address).expect("a tool can connect");
    drop(tool);
    // The plugin also works with no asset plugin: the game then gives the banks to the engine itself.
    engine(&app).load_bank(&bank()).unwrap();
    send(&mut app, PlaySoundEvent::new("click"));
    app.update();
    assert_eq!(engine(&app).active_voice_count(), 1);
}

/// Puts the game clock of Bevy on pause, or lets it go on.
fn pause_the_game(app: &mut App, paused: bool) {
    let mut clock = app.world_mut().resource_mut::<Time<Virtual>>();
    if paused {
        clock.pause();
    } else {
        clock.unpause();
    }
}

/// Whether the bus with this name is on pause in the engine.
fn waits(app: &App, bus: &str) -> bool {
    let bus = engine(app).find_bus(bus).expect("a bus of a loaded bank");
    engine(app).is_bus_paused(bus)
}

#[test]
fn the_sounds_of_the_world_wait_while_the_game_clock_is_on_pause() {
    // The game says in the plugin itself which buses wait.
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        AssetPlugin::default(),
        AriosoPlugin {
            output: Output::Offline(RATE),
            pause: SoundPause::buses(["world"]),
            ..default()
        },
    ));
    let _bank = with_bank(&mut app, bank());
    // The hum plays into the bus "world", and the click plays into the master.
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);
    assert!(heard(&app).0 > 0.01);
    assert!(!waits(&app, "world"));

    // The game is on pause: the hum goes down to silence in a few milliseconds, and then nothing is heard.
    pause_the_game(&mut app, true);
    app.update();
    assert!(waits(&app, "world"));
    heard(&app);
    assert_eq!(heard(&app), (0.0, 0.0));
    assert_eq!(engine(&app).active_voice_count(), 1, "the hum waits");

    // The menu of the pause still makes its sounds.
    send(&mut app, PlaySoundEvent::new("click"));
    app.update();
    assert!(heard(&app).0 > 0.001);
    settle(&app);
    assert_eq!(heard(&app), (0.0, 0.0));

    // A sound of the world that is played during the pause waits too, even in the frame in which the pause starts.
    pause_the_game(&mut app, false);
    app.update();
    settle(&app);
    pause_the_game(&mut app, true);
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    heard(&app);
    assert_eq!(heard(&app), (0.0, 0.0));
    assert_eq!(engine(&app).active_voice_count(), 2, "both hums wait");

    // The pause lasts, and nothing changes.
    for _ in 0..10 {
        app.update();
    }
    assert!(waits(&app, "world"));
    assert_eq!(heard(&app), (0.0, 0.0));

    // The game goes on, and the hum with it.
    pause_the_game(&mut app, false);
    app.update();
    assert!(!waits(&app, "world"));
    settle(&app);
    assert!(heard(&app).0 > 0.01);
    assert_eq!(engine(&app).active_voice_count(), 2);
}

#[test]
fn the_game_clock_stops_no_sound_unless_the_game_says_so() {
    let mut app = app();
    assert_eq!(*app.world().resource::<SoundPause>(), SoundPause::Nothing);
    let _bank = with_bank(&mut app, bank());
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);
    let before = heard(&app).0;

    pause_the_game(&mut app, true);
    app.update();
    app.update();
    assert!(!waits(&app, "world"));
    assert!(!engine(&app).is_bus_paused(arioso::BusId::MASTER));
    settle(&app);
    assert!((heard(&app).0 - before).abs() < before * 0.2);

    // A pause that the game decides by hand, with the name of the bus, is not undone by the plugin.
    assert!(engine(&app).set_bus_paused_named("world", true));
    assert!(!engine(&app).set_bus_paused_named("no such bus", true));
    for _ in 0..3 {
        app.update();
    }
    pause_the_game(&mut app, false);
    for _ in 0..3 {
        app.update();
    }
    assert!(waits(&app, "world"));
    heard(&app);
    assert_eq!(heard(&app), (0.0, 0.0));
    assert!(engine(&app).set_bus_paused_named("world", false));
    settle(&app);
    assert!(heard(&app).0 > 0.01);
}

#[test]
fn every_sound_waits_when_the_game_says_everything() {
    let mut app = app();
    app.insert_resource(SoundPause::Everything);
    let _bank = with_bank(&mut app, bank());
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);

    pause_the_game(&mut app, true);
    app.update();
    assert!(engine(&app).is_bus_paused(arioso::BusId::MASTER));
    // The bus of the world is not on pause itself: it waits because the master waits.
    assert!(!waits(&app, "world"));
    heard(&app);
    // Even a sound that plays into the master waits, and it starts when the game goes on.
    send(&mut app, PlaySoundEvent::new("click"));
    app.update();
    assert_eq!(heard(&app), (0.0, 0.0));
    assert_eq!(engine(&app).active_voice_count(), 2);

    pause_the_game(&mut app, false);
    app.update();
    assert!(!engine(&app).is_bus_paused(arioso::BusId::MASTER));
    assert!(heard(&app).0 > 0.01);
}

#[test]
fn the_game_changes_which_sounds_wait_while_it_runs() {
    let mut app = app();
    let _bank = with_bank(&mut app, bank());
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);
    pause_the_game(&mut app, true);
    app.update();
    assert!(!waits(&app, "world"));

    // The game is already on pause when it names the bus.
    app.insert_resource(SoundPause::buses(["world", "a bus that no bank has"]));
    app.update();
    assert!(waits(&app, "world"));
    // Then it asks for everything, and the bus that it named is no longer on pause itself.
    app.insert_resource(SoundPause::Everything);
    app.update();
    assert!(!waits(&app, "world"));
    assert!(engine(&app).is_bus_paused(arioso::BusId::MASTER));
    heard(&app);
    assert_eq!(heard(&app), (0.0, 0.0));
    // Then it asks for nothing, and every sound goes on, with the game still on pause.
    app.insert_resource(SoundPause::Nothing);
    app.update();
    assert!(!engine(&app).is_bus_paused(arioso::BusId::MASTER));
    settle(&app);
    assert!(heard(&app).0 > 0.01);
}

#[test]
fn a_bank_that_comes_or_changes_during_the_pause_waits_too() {
    let mut app = app();
    app.insert_resource(SoundPause::buses(["world"]));
    pause_the_game(&mut app, true);
    // No bank has the bus yet.
    app.update();
    app.update();

    // The bank comes: its bus is on pause before any of its sounds is heard.
    let handle = with_bank(&mut app, bank());
    app.update();
    assert!(waits(&app, "world"));
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    assert_eq!(heard(&app), (0.0, 0.0));

    // The bank changes: the engine makes its bus again, and the new bus is put on pause.
    let before = engine(&app).find_bus("world");
    change(&mut app, &handle, |bank| bank.parameters[0].value = 0.5);
    load(&mut app);
    app.update();
    assert_ne!(engine(&app).find_bus("world"), before);
    assert!(waits(&app, "world"));
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    assert_eq!(heard(&app), (0.0, 0.0));

    // The game goes on, and the hum is heard from its first frame.
    pause_the_game(&mut app, false);
    app.update();
    assert!(!waits(&app, "world"));
    settle(&app);
    assert!(heard(&app).0 > 0.005);
}

/// The sounds that the game was told have ended, in the order in which it was told.
#[derive(Resource, Default)]
struct Endings(Vec<SoundEnded>);

fn note_ended(mut ended: MessageReader<SoundEnded>, mut all: ResMut<Endings>) {
    all.0.extend(ended.read().cloned());
}

/// Returns the sounds that the game was told have ended since the last time this was asked.
/// Two more frames run first: the plugin tells the game in the first frame, and the game reads it in the second frame.
fn ended(app: &mut App) -> Vec<SoundEnded> {
    app.update();
    app.update();
    std::mem::take(&mut app.world_mut().resource_mut::<Endings>().0)
}

/// The sounds that the game was told have started, in the order in which it was told.
#[derive(Resource, Default)]
struct Starts(Vec<SoundStarted>);

fn note_started(mut started: MessageReader<SoundStarted>, mut all: ResMut<Starts>) {
    all.0.extend(started.read().cloned());
}

/// Returns the sounds that the game was told have started since the last time this was asked.
/// Two frames run first, as for [`ended`].
fn started(app: &mut App) -> Vec<SoundStarted> {
    app.update();
    app.update();
    std::mem::take(&mut app.world_mut().resource_mut::<Starts>().0)
}

/// The names, the entities and the reasons of the sounds that have ended, in the order of the names.
fn endings(app: &mut App) -> Vec<(Option<String>, Option<Entity>, EndReason)> {
    let ended = ended(app).into_iter();
    let mut all: Vec<_> = ended.map(|s| (s.event, s.entity, s.why)).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

#[test]
fn the_game_is_told_which_sounds_have_ended_and_why() {
    use EndReason::{Finished, NotPlayed, Stopped};
    let mut app = app();
    let handle = with_bank(&mut app, bank());
    let thing = app.world_mut().spawn(SoundEmitter::default()).id();
    let name = |name: &str| Some(name.to_owned());
    send(&mut app, PlaySoundEvent::on("click", thing));
    send(&mut app, PlaySoundEvent::new("hum"));
    assert_eq!(endings(&mut app), []);
    // The click plays to its end, and the hum goes on.
    settle(&app);
    assert_eq!(endings(&mut app), [(name("click"), Some(thing), Finished)]);
    assert_eq!(endings(&mut app), []);
    send(&mut app, StopSoundEvent::new("hum"));
    app.update();
    settle(&app);
    let told = ended(&mut app);
    assert_eq!(told.len(), 1);
    assert!(told[0].is("hum") && !told[0].is("click"));
    assert_eq!((told[0].entity, told[0].why), (None, Stopped));

    // The entity goes away with its sound: the game is still told which entity it was.
    send(&mut app, PlaySoundEvent::on("hum", thing));
    app.update();
    settle(&app);
    app.world_mut().despawn(thing);
    settle(&app);
    assert_eq!(endings(&mut app), [(name("hum"), Some(thing), Stopped)]);

    // A sound that the game started by its name on the engine has its name too, and the voice that the engine gave.
    let voice = engine(&app).play("click").unwrap();
    let place = engine(&app).play_at("click", Vec3::X).unwrap();
    settle(&app);
    let told = ended(&mut app);
    assert!(told.iter().all(|sound| sound.is("click")));
    let voices: Vec<_> = told.iter().map(|sound| sound.voice).collect();
    assert!(voices.len() == 2 && voices.contains(&voice) && voices.contains(&place));
    // The engine alone knows no name, but the entity is found.
    let other = app.world_mut().spawn(SoundEmitter::default()).id();
    app.update();
    let emitter = app.world().get::<EmitterLink>(other).unwrap().id().unwrap();
    let click = engine(&app).find_event("click").unwrap();
    engine(&app).post_event_on(emitter, click);
    settle(&app);
    assert_eq!(endings(&mut app), [(None, Some(other), Finished)]);

    // The bank goes away: its sounds stop, and their names are still told.
    send(&mut app, PlaySoundEvent::new("hum"));
    app.update();
    settle(&app);
    drop(handle);
    after_a_bank_went(&mut app);
    settle(&app);
    assert_eq!(endings(&mut app), [(name("hum"), None, Stopped)]);

    // An event with no sound never plays, and the game does not wait for it for ever.
    let silent = Bank {
        events: vec![BankEvent::new("silent", Vec::<String>::new())],
        ..Bank::default()
    };
    let _silent = with_bank(&mut app, silent);
    send(&mut app, PlaySoundEvent::new("silent"));
    assert_eq!(endings(&mut app), [(name("silent"), None, NotPlayed)]);
    // A name that no bank has starts no sound.
    send(&mut app, PlaySoundEvent::new("nothing"));
    assert_eq!(endings(&mut app), []);
}

#[test]
fn the_game_is_told_which_sounds_have_started() {
    let mut app = app();
    let mut bank = bank();
    bank.events.push(BankEvent::new("either", ["tick", "tone"]));
    let _handle = with_bank(&mut app, bank);
    let thing = app.world_mut().spawn(SoundEmitter::default()).id();
    assert_eq!(started(&mut app), []);

    // A sound of a message, on an entity: the message gives the voice, and the game can stop this one sound.
    send(&mut app, PlaySoundEvent::on("hum", thing));
    let told = started(&mut app);
    assert_eq!(told.len(), 1);
    let hum = &told[0];
    assert!(hum.is("hum") && !hum.is("click"));
    assert_eq!(
        (hum.sound.as_deref(), hum.entity),
        (Some("tone"), Some(thing))
    );
    assert!(engine(&app).is_voice_active(hum.voice));
    engine(&app).stop(hum.voice);
    settle(&app);
    assert_eq!(engine(&app).active_voice_count(), 0);
    assert_eq!(ended(&mut app)[0].voice, hum.voice);

    // The two sounds of an event, one after the other, and the message names each one.
    send(&mut app, PlaySoundEvent::new("either"));
    send(&mut app, PlaySoundEvent::new("either"));
    let mut chosen: Vec<_> = started(&mut app).into_iter().map(|s| s.sound).collect();
    chosen.sort();
    assert_eq!(chosen, [Some("tick".to_owned()), Some("tone".to_owned())]);

    // A sound that the game starts by its name itself is told too, and each sound is told one time.
    let voice = engine(&app).play("click").unwrap();
    let told = started(&mut app);
    assert_eq!(
        (told.len(), told[0].voice, told[0].entity),
        (1, voice, None)
    );
    assert_eq!(started(&mut app), []);

    // A name that no bank has starts nothing.
    send(&mut app, PlaySoundEvent::new("nothing"));
    assert_eq!(started(&mut app), []);
}

#[test]
fn a_sound_that_starts_and_ends_in_one_frame_is_told_twice() {
    let mut app = app();
    let _handle = with_bank(&mut app, bank());
    let voice = engine(&app).play("click").unwrap();
    settle(&app);
    assert!(!engine(&app).is_voice_active(voice));
    let told = started(&mut app);
    assert_eq!((told.len(), told[0].voice), (1, voice));
    let ends = std::mem::take(&mut app.world_mut().resource_mut::<Endings>().0);
    assert_eq!((ends.len(), ends[0].voice), (1, voice));
}

#[test]
fn the_game_knows_which_sound_an_event_chose() {
    let mut app = app();
    let mut bank = bank();
    bank.events.push(BankEvent::new("either", ["tick", "tone"]));
    let handle = with_bank(&mut app, bank);
    // With two sounds, the event takes one and then the other.
    let voices = [(); 2].map(|_| engine(&app).play("either").unwrap());
    let mut chosen = voices.map(|voice| engine(&app).sound_name(voice).unwrap());
    let tick = voices[chosen.iter().position(|sound| sound == "tick").unwrap()];
    chosen.sort();
    assert_eq!(chosen, ["tick", "tone"]);

    // The short sound ends, and the message has its name.
    let told = |app: &mut App| -> Vec<_> {
        let ended = ended(app).into_iter();
        ended.map(|s| (s.voice, s.event, s.sound)).collect()
    };
    let name = |name: &str| Some(name.to_owned());
    engine(&app).render(&mut vec![0.0; RATE as usize / 2]);
    let short = told(&mut app);
    assert!(
        short.contains(&(tick, name("either"), name("tick"))),
        "{short:?}"
    );
    assert_eq!(engine(&app).sound_name(tick), None);

    // A sound that the game started with a function of the engine itself has the name of its sound too.
    let click = engine(&app).find_event("click").unwrap();
    let voice = engine(&app).post_event(click, arioso::VoicePosition::Fixed);
    assert_eq!(engine(&app).sound_name(voice), None);
    settle(&app);
    assert!(told(&mut app).contains(&(voice, None, name("tick"))));

    // When the bank goes away, its sounds stop, and the message still has the name.
    let hum = engine(&app).play("hum").unwrap();
    assert_eq!(engine(&app).sound_name(hum), name("tone"));
    settle(&app);
    ended(&mut app);
    drop(handle);
    app.update();
    app.update();
    settle(&app);
    assert_eq!(engine(&app).find_event("hum"), None);
    let last = told(&mut app);
    assert!(last.contains(&(hum, name("hum"), name("tone"))), "{last:?}");
}

/// One second of a tone that never comes to rest, as a sound that plays one time (`line`) and as a music with an introduction (`theme`).
fn long_bank() -> Bank {
    let second = arioso::Clip {
        samples: (0..RATE).map(|i| (i as f32 * 0.05).sin() * 0.5).collect(),
        sample_rate: RATE,
        channels: 1,
    };
    Bank {
        sounds: vec![BankSound::new("second", arioso::encode_wav(&second))],
        events: vec![
            BankEvent::new("line", ["second"]),
            BankEvent {
                looping: true,
                loop_region: Some(arioso::LoopRegion {
                    start: 0.4,
                    end: Some(0.8),
                }),
                ..BankEvent::new("theme", ["second"])
            },
        ],
        ..Bank::default()
    }
}

#[test]
fn a_sound_starts_at_the_place_that_the_game_says() {
    let mut app = app();
    let _bank = with_bank(&mut app, long_bank());
    let thing = app.world_mut().spawn(SoundEmitter::default()).id();
    // Each of these sounds has a quarter of a second to play, and the last one has a whole second.
    send(&mut app, PlaySoundEvent::new("line").starting_at(0.75));
    send(
        &mut app,
        PlaySoundEvent::on("line", thing).starting_at(0.75),
    );
    send(&mut app, PlaySoundEvent::new("line").starting_at(f64::NAN));
    app.update();
    for _ in 0..2 {
        heard(&app);
    }
    assert_eq!(ended(&mut app), []);
    heard(&app);
    let mut places: Vec<_> = ended(&mut app).iter().map(|sound| sound.entity).collect();
    places.sort();
    assert_eq!(places, [None, Some(thing)]);
    for _ in 0..6 {
        heard(&app);
    }
    assert_eq!(ended(&mut app), []);
    heard(&app);
    heard(&app);
    assert_eq!(ended(&mut app).len(), 1);
}

#[test]
fn a_music_with_an_introduction_repeats_only_its_part_and_goes_to_another_place() {
    let mut app = app();
    let _bank = with_bank(&mut app, long_bank());
    let voice = engine(&app).play("theme").unwrap();
    let at = |app: &App| engine(app).voice_progress(voice).unwrap().position;
    for _ in 0..7 {
        heard(&app);
    }
    assert!((at(&app) - 0.7).abs() < 0.001, "{}", at(&app));
    // At 0.8 the music goes back to 0.4, and not to its start.
    for _ in 0..2 {
        heard(&app);
    }
    assert!((at(&app) - 0.5).abs() < 0.001, "{}", at(&app));
    engine(&app).seek(voice, 0.1);
    for _ in 0..3 {
        heard(&app);
    }
    assert!((0.1..0.4).contains(&at(&app)), "{}", at(&app));
    assert_eq!(ended(&mut app), []);
}

#[test]
fn a_sound_that_waited_for_its_bank_starts_at_its_place_too() {
    let mut app = app();
    app.insert_resource(EarlyMessages::KeepSome);
    let _bank = give(&mut app, long_bank());
    let line = PlaySoundEvent::new("line").starting_at(0.75);
    send(&mut app, line.waiting());
    load(&mut app);
    app.update();
    assert_eq!(engine(&app).active_voice_count(), 1);
    for _ in 0..3 {
        heard(&app);
    }
    let told = ended(&mut app);
    assert!(told.len() == 1 && told[0].is("line"), "{told:?}");
}

#[test]
fn an_engine_that_plays_nothing_tells_the_game_that_nothing_played() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AriosoPlugin {
            output: Output::Nothing,
            ..default()
        },
    ));
    app.init_resource::<Endings>()
        .add_systems(Update, note_ended);
    app.init_resource::<Starts>()
        .add_systems(Update, note_started);
    engine(&app).load_bank(&bank()).unwrap();
    send(&mut app, PlaySoundEvent::new("click").starting_at(0.1));
    let told = ended(&mut app);
    assert!(told.len() == 1 && told[0].is("click"), "{told:?}");
    assert_eq!(told[0].why, EndReason::NotPlayed);
    // It did not start.
    assert_eq!(started(&mut app), []);
}
