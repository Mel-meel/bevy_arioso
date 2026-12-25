// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A motor that turns around the listener, with no window.
//! The motor is heard on one side, then behind, then on the other side, and its pitch follows its speed.
//!
//! ```sh
//! cargo run --example orbit
//! cargo run --example orbit -- --silent   # the same, with no sound
//! cargo run --example orbit -- --studio   # arioso-studio can watch and tune the example while it runs
//! ```
//!
//! The example makes its sound bank in code, so it needs no file.
//! A game usually loads its banks from files: `asset_server.load("game.bank.ron")`.

use std::time::Duration;

use bevy::app::ScheduleRunnerPlugin;
use bevy::log::LogPlugin;
use bevy::prelude::*;
use bevy_arioso::arioso::{
    Attenuation, Bank, BankBinding, BankEvent, BankParameter, BankSound, BankTarget, Curve,
};
use bevy_arioso::prelude::*;

/// How long the example runs, in seconds.
const LASTS: f32 = 12.0;
/// The distance between the motor and the listener.
const RADIUS: f32 = 8.0;

fn main() {
    let asked = |option: &str| std::env::args().any(|given| given == option);
    let frame = Duration::from_secs_f64(1.0 / 60.0);
    App::new()
        .add_plugins((
            MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(frame)),
            LogPlugin::default(),
            TransformPlugin,
            AssetPlugin::default(),
            AriosoPlugin {
                output: if asked("--silent") {
                    Output::Nothing
                } else {
                    Output::Device
                },
                studio: if asked("--studio") {
                    StudioLink::tune()
                } else {
                    StudioLink::Off
                },
                ..default()
            },
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (start_the_motor, turn, leave, say_what_ended))
        .run();
}

/// Keeps the bank in the engine: the bank stays for as long as this handle exists.
#[derive(Resource)]
struct Sounds(
    #[expect(dead_code, reason = "the handle only keeps the bank loaded")] Handle<SoundBank>,
);

/// The thing that turns around the listener.
#[derive(Component)]
struct Motor;

/// A bank with one looping event, `motor`, and one parameter, `revs`.
/// The parameter makes the motor higher and louder.
fn bank() -> Bank {
    let hum = bevy_arioso::arioso::synth::engine_hum(48_000);
    Bank {
        sounds: vec![BankSound::new("hum", bevy_arioso::arioso::encode_wav(&hum))],
        parameters: vec![BankParameter::new("revs", 0.0)],
        events: vec![BankEvent {
            looping: true,
            fade_in: 0.5,
            fade_out: 1.0,
            attenuation: Some(Attenuation {
                min_distance: 2.0,
                ..Attenuation::linear(40.0)
            }),
            ..BankEvent::new("motor", ["hum"])
        }],
        bindings: vec![
            BankBinding {
                parameter: "revs".to_owned(),
                target: BankTarget::EventPitch("motor".to_owned()),
                curve: Curve::linear((0.0, 0.7), (1.0, 1.6)),
            },
            BankBinding {
                parameter: "revs".to_owned(),
                target: BankTarget::EventGain("motor".to_owned()),
                curve: Curve::linear((0.0, 0.5), (1.0, 1.0)),
            },
        ],
        ..Bank::default()
    }
}

fn setup(mut commands: Commands, mut banks: ResMut<Assets<SoundBank>>) {
    commands.insert_resource(Sounds(banks.add(SoundBank::from(bank()))));
    // The listener is at the middle, and faces -Z.
    commands.spawn((Transform::default(), SoundListener));
    // The motor starts in front of the listener.
    commands.spawn((
        Transform::from_xyz(0.0, 0.0, -RADIUS),
        SoundEmitter::default(),
        Motor,
    ));
}

/// Plays the event on the motor when the engine has the bank.
fn start_the_motor(
    mut loaded: MessageReader<SoundBankLoaded>,
    mut sounds: MessageWriter<PlaySoundEvent>,
    motor: Single<Entity, With<Motor>>,
) {
    for _ in loaded.read() {
        info!("the bank is loaded: the motor starts");
        sounds.write(PlaySoundEvent::on("motor", *motor));
    }
}

/// Moves the motor around the listener, faster and faster, and gives its speed to the `revs` parameter.
fn turn(
    time: Res<Time>,
    motor: Single<(Entity, &mut Transform), With<Motor>>,
    mut parameters: MessageWriter<SetSoundParameter>,
) {
    let (entity, mut transform) = motor.into_inner();
    let revs = (time.elapsed_secs() / LASTS).clamp(0.0, 1.0);
    // The angle grows faster as the motor speeds up: one turn at first, then more.
    let angle = time.elapsed_secs() * (0.5 + 2.0 * revs);
    transform.translation = Vec3::new(angle.sin(), 0.0, -angle.cos()) * RADIUS;
    // The value belongs to this motor alone: another motor would have its own value.
    parameters.write(SetSoundParameter::on("revs", revs, entity));
}

/// Says which sounds have ended, and why.
fn say_what_ended(mut ended: MessageReader<SoundEnded>) {
    for sound in ended.read() {
        let name = sound.event.as_deref().unwrap_or("a sound with no name");
        info!("{name} has ended: {:?}", sound.why);
    }
}

/// Stops the motor near the end, and then ends the example.
fn leave(
    time: Res<Time>,
    mut stopped: Local<bool>,
    mut stops: MessageWriter<StopSoundEvent>,
    mut exit: MessageWriter<AppExit>,
) {
    if time.elapsed_secs() > LASTS && !*stopped {
        info!("the motor stops");
        stops.write(StopSoundEvent::new("motor"));
        *stopped = true;
    }
    if time.elapsed_secs() > LASTS + 1.5 {
        exit.write(AppExit::Success);
    }
}
