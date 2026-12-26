# bevy_arioso

`bevy_arioso` is a plugin that gives the [`arioso`](https://crates.io/crates/arioso) audio middleware to a game made with [Bevy](https://bevy.org).

`arioso` is an audio engine with events, parameters and sound banks, on top of a mixer with buses, effects and spatialization.
A game can use `arioso` by hand: make the engine, load the banks, and tell the engine at every frame where everything is.
This plugin does that work, in the way of Bevy: with a resource, assets, components and messages.

| `bevy_arioso` | Bevy | `arioso` |
| --- | --- | --- |
| 0.0.3 | 0.20 | 0.0.5 |
| 0.0.2 | 0.20 | 0.0.4 |
| 0.0.1 | 0.20 | 0.0.3 |

The plugin is young, like `arioso` itself.
Its interface can change from one version to the next version.

## What it does

- **The engine**: the plugin makes the audio engine and keeps it in a resource, `SoundEngine`.
  Every function of the engine can be called on this resource.
- **Sound banks as assets**: the game loads a bank with the asset server, and the plugin gives the bank to the engine.
  The engine takes the bank away from the main thread, so the game does not wait while the sounds are decoded.
  When the file of a bank changes while the game runs, the plugin gives the new bank to the engine.
- **The listener**: one entity hears the game, usually the camera.
  The plugin tells the engine where this entity is and how it is turned.
- **Emitters**: an entity that makes sound has an emitter in the engine.
  The plugin moves the emitter with the entity, and removes the emitter when the entity goes away.
- **The Doppler effect**: the plugin gives the velocities of the listener and of the emitters to the engine.
  The plugin computes a velocity from the movement of the entity, or the game gives the velocity.
- **Messages with names**: a system of the game says "play this event on this entity", "stop this event" or "set this parameter", with the names that the banks give.
  The game chooses what happens to a message that comes before its bank is ready.
- **The start and the end of a sound**: the plugin tells the game which sounds have started, for example to show the text of a line, and which sounds have ended, and why, for example to say the next line of a dialogue.
- **The pause of the game**: when the game clock of Bevy is on pause, the sounds that the game chooses wait, and they continue later from the same place.
- **The studio**: when the game asks for it, the `arioso-studio` tool can watch the engine and tune the game while the game runs.

## Using it

```toml
[dependencies]
bevy = "0.20"
bevy_arioso = "0.0.3"
```

```rust
use bevy::prelude::*;
use bevy_arioso::prelude::*;

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, AriosoPlugin::default()))
        .add_systems(Startup, setup)
        .add_systems(Update, start_the_music)
        .run();
}

/// Keeps the bank loaded: the bank stays in the engine for as long as this handle exists.
#[derive(Resource)]
struct GameSounds(Handle<SoundBank>);

fn setup(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(GameSounds(assets.load("game.bank.ron")));
    // The camera hears the game.
    commands.spawn((Transform::default(), SoundListener));
    // A thing that makes sound, ten units in front of the camera.
    commands.spawn((Transform::from_xyz(0.0, 0.0, -10.0), SoundEmitter::default()));
}

/// Plays the music when the bank is ready.
fn start_the_music(
    mut loaded: MessageReader<SoundBankLoaded>,
    mut sounds: MessageWriter<PlaySoundEvent>,
) {
    for _ in loaded.read() {
        sounds.write(PlaySoundEvent::new("music"));
    }
}
```

Add the plugin after the plugins of Bevy.
The plugin does not use `bevy_audio`, and the two do not know about each other.
A game that uses this plugin for all its sound can turn the audio features of Bevy off.

## Sound banks

A sound bank holds recordings, buses with their effects, events, parameters, and what the parameters control.
Each of these things has a name, and the game uses the names.
The documentation of `arioso` says how to write a bank.

The plugin reads two kinds of file:

- `game.bank.ron`: the description of a bank, in text.
  The description names the files of its sounds, and these names are relative to the place of the description.
  This kind is good while the game is being made: a person changes the text, and the game loads the bank again.
- `game.bank`: a bank that the `arioso-bank` tool made from a description.
  This is one file, with the sounds in it.

```rust
let bank: Handle<SoundBank> = asset_server.load("game.bank.ron");
```

The bank is in the engine for as long as the game keeps a strong handle to it.
When the last strong handle is dropped, the plugin removes the bank from the engine.

The engine decodes the sounds of a bank when it takes the bank, and this takes time for a large bank.
So the engine takes each bank in a task of Bevy, away from the main thread, and the frames of the game go on during this time.
The bank is ready a short time after its file is read:

- The plugin sends a `SoundBankLoaded` message each time the engine has taken a bank.
- `SoundBanks::is_loaded` tells whether the engine has a bank now.
- `SoundBanks::is_busy` tells whether the engine still has a bank to take, for example to show a loading screen.

An event that is played before its bank is ready cannot make a sound at that moment.
The game chooses what the plugin does then (see "What the game asks for too early" below).

The engine refuses a bank that has a mistake, for example an event that plays into a bus that no loaded bank has.
The plugin then sends a `SoundBankRefused` message with the reason, and `SoundBanks::is_refused` tells it for as long as the bank stays as it is.

The engine takes one bank at a time, in the order in which the banks were loaded.
A bank can name the buses, the parameters and the events of a bank that was loaded before it.
So when a bank changes or goes away, the banks that use its names go out of the engine with it, and they come back after it.
The banks that use none of its names stay in the engine, and their sounds play on.
A bank that the engine refused is tried again when a bank with the names that it needs arrives.

The tasks of Bevy have their own threads when Bevy is built with its `multi_threaded` feature, as it is by default.
Without this feature, the tasks run on the main thread, and the game waits as it would with no task.

With the `file_watcher` feature of Bevy, a bank is loaded again when its file changes, or when one of its sound files changes.
The sounds that play from the old bank stop, and so do the sounds of the banks that use its names.
The names of the bank are not in the engine while the engine takes the new bank.

A game can also make a bank in code, and add it to `Assets<SoundBank>`.
The example of this crate does this.

### What the game asks for too early

A game asks for something too early when it names an event or a parameter of a bank that the engine does not have yet, while the engine is still taking banks.
This happens at the start of a game, and for a short time each time a bank is loaded again.
The plugin can lose what was asked, or keep it for when the bank arrives.
The game chooses, because each choice has a cost:

```rust
app.add_plugins(AriosoPlugin {
    early: EarlyMessages::KeepSome,
    ..default()
});
```

| `EarlyMessages` | What the plugin does | What it gives | What it costs |
| --- | --- | --- | --- |
| `Lose` (at the start) | Nothing is kept. The plugin says in the log what was lost, one time for each name. | Nothing is ever heard late. The game always knows what plays. | The game must wait itself, with `SoundBankLoaded` or `SoundBanks::is_busy`. A music that starts too early never starts. A parameter that is set too early stays at the value of its bank, and only the log shows it. |
| `KeepAll` | Every event to play is kept, and the last value of every parameter. All of it is done when the bank arrives. | The game asks for what it wants when it wants, and never looks at the banks. | A sound can be heard late, when it means nothing: a shot, two seconds after the shot. All the kept sounds play in the same frame, so many of them make one loud burst. No more than 1024 events are kept. |
| `KeepSome` | The last value of every parameter is kept. An event is kept only if its message says so. | A music starts as soon as it can, the parameters are right, and no shot is heard late. | The game must say, for each sound, whether the sound can wait. An event that does not say so is lost, with a warning. |

With `KeepSome`, a message says that its sound can wait:

```rust
// The music can start late.
sounds.write(PlaySoundEvent::new("music").waiting());
// A shot that is late is wrong.
sounds.write(PlaySoundEvent::on("shot", gun));
```

For the sounds that are kept, with `KeepAll` or with `KeepSome`:

- A sound that waits to play on an entity plays where the entity is when the bank arrives.
  If the entity is gone by then, the sound does not play.
- A `StopSoundEvent` for an event whose sounds wait makes these sounds not start at all.
  A `StopSoundEmitter` does the same for the sounds that wait to play on its entity.
- When the engine has taken every bank and a name is still in no bank, the name is a mistake: what was asked is lost, with a warning.

`EarlyMessages` is a resource, so the game can change it while it runs.
For example, a game can keep everything during its loading screen, and lose everything after it.

## The listener and the emitters

```rust
// The entity that hears the game.
commands.spawn((Camera3d::default(), SoundListener));

// An entity that makes sound.
let car = commands.spawn((Transform::from_xyz(30.0, 0.0, 0.0), SoundEmitter::default())).id();
```

The listener faces the direction that its entity faces (`-Z` of the entity), and the top of its head is the top of the entity (`+Y`).
The plugin uses the place of each entity in the world (`GlobalTransform`).

A `SoundEmitter` also says how much the entity is hidden:

```rust
commands.spawn((
    Transform::from_xyz(30.0, 0.0, 0.0),
    SoundEmitter {
        // Behind a wall: quieter, and with fewer high frequencies.
        occlusion: 0.8,
        ..default()
    },
));
```

When an emitter is removed, or when its entity is despawned, the sounds of the entity stop.
Set `stops_when_removed` to `false` to let the sounds end at the last place of the entity.
Do this only for sounds that end by themselves: a looping sound would play for ever.

`SoundListener`, `SoundEmitter` and `SoundVelocity` implement `Reflect`, so an editor can add them to an entity, show them and change their fields.
Their type paths start with the name of the crate, for example `bevy_arioso::SoundEmitter`.

### Velocities

The engine uses the velocities of the listener and of the emitters for the Doppler effect.
A thing that comes nearer is heard higher, and a thing that goes away is heard lower.

Without anything from the game, the plugin computes each velocity from the movement of the entity.
The plugin does not use the movement of one frame as it is:

- It smooths the velocity over a tenth of a second.
  A thing that the game moves in `FixedUpdate` stays where it is for some frames and then moves all at once, and without this the sound would go up and down with it.
- It gives no velocity to a thing that jumps: a player that starts again, a camera that cuts to another view.
  A thing has jumped when it went further in one frame than the fastest thing goes in that tenth of a second.
  The fastest thing moves at the speed of sound, 343 units per second, so this is 34.3 units.

`SoundMotion` holds these two values, and a game can change them:

```rust
app.add_plugins(AriosoPlugin {
    // A world in centimetres, with things that the game moves 30 times each second.
    motion: SoundMotion { over: 0.3, fastest: 34_300.0 },
    ..default()
});
```

A velocity that changes is heard in full after about the time of `over`.
With `over: 0.0`, the velocity is the movement of the last frame, as it is.

When the game knows the velocity better, for example from a physics engine, the game gives it:

```rust
commands.entity(car).insert(SoundVelocity(Vec3::new(0.0, 0.0, -25.0)));
```

Give a velocity to a thing that really moves faster than sound, because the plugin takes its movement for a jump.
Give a velocity of zero to a thing that jumps a shorter way than 34.3 units, because the plugin takes this jump for a fast movement.

## Events and parameters

The game sends messages, and the plugin gives them to the engine at the end of the frame.

```rust
fn sounds(
    mut play: MessageWriter<PlaySoundEvent>,
    mut stop: MessageWriter<StopSoundEvent>,
    mut set: MessageWriter<SetSoundParameter>,
) {
    // With no place: the same in both ears. This is for music and for the user interface.
    play.write(PlaySoundEvent::new("click"));
    // At a place in the world. The sound stays there.
    play.write(PlaySoundEvent::at("explosion", Vec3::new(4.0, 0.0, -12.0)));
    // On an entity. The sound follows the entity.
    play.write(PlaySoundEvent::on("motor", car));

    // Stop every sound of an event, over the time that the event gives, or over a time that the game gives.
    stop.write(StopSoundEvent::new("motor"));
    stop.write(StopSoundEvent::over("music", 2.0));

    // A parameter for the whole game, or for one entity.
    set.write(SetSoundParameter::new("depth", 0.4));
    set.write(SetSoundParameter::on("revs", 0.7, car));
}
```

An event can be played on an entity in the same frame in which the entity is spawned.
A parameter that is set in a frame applies to the events that are played in the same frame.

If no loaded bank has the name, nothing happens, and the plugin says so one time in the log.

A `PlaySoundEvent` does not give back the voice that it started, but a `SoundStarted` message comes for it in the next frame, with the voice (see "The start of a sound" below).
A system that needs the voice calls the engine itself:

```rust
fn shoot(engine: Res<SoundEngine>, guns: Query<&EmitterLink>) {
    // By name, with no place or at a place.
    let voice = engine.play("click");
    // Every function of `arioso::AudioEngine` is there.
    if let (Some(shot), Some(gun)) = (engine.find_event("shot"), guns.iter().next().and_then(EmitterLink::id)) {
        let voice = engine.post_event_on(gun, shot);
        engine.set_voice_pitch(voice, 1.2);
    }
}
```

`EmitterLink` is the component that the plugin adds to each emitter.
It gives the emitter of the entity in the engine, from the end of the frame in which the entity got its `SoundEmitter`.

### The start of a sound

An event with several sounds chooses one of them each time it is played.
The plugin sends a `SoundStarted` message for each sound that it starts by the name of its event, and this message says which sound the event chose.
So a game can show the text of the line that is said:

```rust
fn show_the_text(mut started: MessageReader<SoundStarted>) {
    for sound in started.read() {
        if sound.is("greeting") {
            // For example "hello" or "good_morning", as the bank names its sounds.
            let said = sound.sound.as_deref();
        }
    }
}
```

The message also gives the entity that the sound plays on, and the voice.
It comes in the frame after the start of the sound.
A system that starts a sound itself with `engine.play` can ask at once: `engine.sound_name(voice)`.

A sound that cannot play at all sends no `SoundStarted`, and sends only a `SoundEnded`.

### The end of a sound

The plugin sends a `SoundEnded` message for each sound that has ended:

```rust
fn answer(mut ended: MessageReader<SoundEnded>, mut sounds: MessageWriter<PlaySoundEvent>) {
    for sound in ended.read() {
        if sound.is("question") && sound.why == EndReason::Finished {
            sounds.write(PlaySoundEvent::new("answer"));
        }
    }
}
```

The message gives the name of the event, the name of the sound that the event chose, the entity that the sound was played on, the voice, and the reason:

| `EndReason` | What happened |
| --- | --- |
| `Finished` | The sound played to its end. |
| `Stopped` | The game stopped the sound, or its entity or its bank went away. |
| `Replaced` | The engine cut the sound off to make room for a sound that matters more. |
| `NotPlayed` | The sound never played: its event has no sound, there was no room for it, or the engine plays nothing at all. |

Look at the reason before you play the same event again.
With `Output::Nothing`, each sound ends at once with `NotPlayed`, and the game would ask for it again at every frame.

A sound that loops ends only when it is stopped.
An event with a name that no loaded bank has starts no sound, so no message comes for it.
The engine gives each ended sound one time only, and the plugin takes them all: read this message, and do not call `ended_voices` on the engine.

### The gain of a sound

When one recording of an event is louder than the others, the bank gives it a gain, and its file stays as it is:

```ron
// In the sounds of the bank. The gain is 1 when the bank does not say it.
Sound(name: "step_4", file: "audio/step_4.wav", gain: 0.27),
```

### The place in a sound

A sound can start at another place than its start.
A game can also ask how far a sound has come, and make it go on from another place:

```rust
/// The music of the village: its voice, and the place where it was when the player left.
#[derive(Resource, Default)]
struct VillageMusic {
    voice: Option<VoiceId>,
    place: f64,
}

fn enter(engine: Res<SoundEngine>, mut music: ResMut<VillageMusic>) {
    music.voice = engine.play("village");
    if let Some(voice) = music.voice {
        // The music goes on from the place where it was, and its start is not heard.
        engine.seek(voice, music.place);
    }
}

fn leave(engine: Res<SoundEngine>, mut music: ResMut<VillageMusic>) {
    if let Some(voice) = music.voice.take() {
        music.place = engine.voice_progress(voice).map_or(0.0, |progress| progress.position);
        engine.stop(voice);
    }
}
```

`VoiceId` is in `bevy_arioso::arioso`.
A game that does not need the voice says the place in its message: `PlaySoundEvent::new("village").starting_at(12.5)`.

### A music with an introduction

A sound that loops can repeat only a part of itself.
What comes before this part is heard one time, and nothing changes in the code of the game, because the bank says it:

```ron
// In the events of the bank. The times are in seconds. Without `loop_end`, the part goes to the end of the sound.
Event(name: "music", sounds: ["theme"], looping: true, loop_start: 4.5, loop_end: 68.5),
```

## The pause of the game

A game on pause usually wants the sounds of its world to wait, and the sounds of its menu to play on.
So the game says which buses wait while the game clock of Bevy (`Time<Virtual>`) is on pause:

```rust
AriosoPlugin {
    // The bus "world" of a sound bank waits, with every bus that plays into it.
    pause: SoundPause::buses(["world"]),
    ..default()
}
```

```rust
fn open_the_menu(mut clock: ResMut<Time<Virtual>>) {
    // The sounds of the world wait from here.
    clock.pause();
}

fn close_the_menu(mut clock: ResMut<Time<Virtual>>) {
    // Each sound of the world continues from the place where it stopped.
    clock.unpause();
}
```

Everything that plays into a bus on pause waits: the sounds, the fades, the music that is decoded while it plays, and the tails of the effects.
The bus takes a few milliseconds to stop and to come back, so nothing clicks.
An event that is played on such a bus during the pause starts when the game goes on.
An event that is stopped during the pause stops at once.

`SoundPause::Nothing` is the default: the game clock stops no sound.
`SoundPause::Everything` makes every sound wait, the sounds of the menu too.
`SoundPause` is a resource, so the game can change it while it runs.
A bank can be loaded, or loaded again, during the pause: its bus waits as soon as the engine has the bank.

A game that does not use the game clock for its pause puts a bus on pause by hand:

```rust
fn pause_by_hand(engine: Res<SoundEngine>) {
    // By name. Every function of `arioso::AudioEngine` is there too, like `set_bus_paused` and `is_bus_paused`.
    engine.set_bus_paused_named("world", true);
}
```

The plugin only lets go on the buses that it put on pause itself.
So do not name in `SoundPause` a bus that the game also puts on pause by hand.

## The studio

`arioso-studio` is a tool that watches the engine of a game while the game runs, and tunes it: the gain of a bus, whether a bus is on pause, the settings of an effect, the value of a parameter.
The game says whether a tool can do this:

```rust
AriosoPlugin {
    // Only in the builds for the people who make the game.
    studio: if cfg!(debug_assertions) {
        StudioLink::tune()
    } else {
        StudioLink::Off
    },
    ..default()
}
```

`StudioLink::watch()` lets a tool watch and change nothing.
Both use `127.0.0.1:7979`: any program on the same machine can connect, and no other machine can.
`StudioLink::Watch(address)` and `StudioLink::Tune(address)` take another address.
Give an address that other machines can reach only on a network where everyone is trusted.

## With no output device

```rust
AriosoPlugin {
    // The engine mixes nothing at all: for a game server.
    output: Output::Nothing,
    ..default()
}
```

`Output::Offline(48_000)` gives an engine that plays to the program itself: the program asks for the sound with `engine.render(&mut samples)`.
The tests of this crate use it, so they open no device and nothing is heard when they run.

By default (`Output::Device`), the engine plays to the output device of the system.
The engine also runs when there is no device, and it takes a device when one appears.

## The order of the systems

The systems of the plugin run in `PostUpdate`, after Bevy computes the places of the entities, in this order (`AriosoSystems`):

1. `Banks`: the banks that were loaded, changed or removed are given to the engine, which takes them away from the main thread.
   A bank that the engine finishes in a frame is there for the messages of the same frame.
2. `Pause`: the buses that wait with the game clock are put on pause, or go on.
3. `Places`: the engine is told where the listener and the emitters are.
4. `Messages`: the messages of the game are given to the engine: first the parameters, then the stops, then the events to play.
5. `Ended`: the game is told which sounds have started, and which sounds have ended.

## The example

```sh
cargo run --example orbit
cargo run --example orbit -- --silent   # the same, with no sound
cargo run --example orbit -- --studio   # arioso-studio can watch and tune the example
```

A motor turns around the listener, faster and faster, with no window.

## What is not done yet

- When a changed bank has a mistake, the engine refuses it, and the old bank is already gone.
  The bank comes back when its file is right again.
- The places are the places of Bevy, in single precision.
  A game with a very large world must keep the listener near the origin.
- Only a pause of the game clock makes the sounds wait.
  A game clock that runs slower or faster does not change the speed of the sounds.

## License

The license is the [Mozilla Public License 2.0](LICENSE).
In short: you can use the crate in any program, open or closed.
If you change the files of this crate, you must publish these changes under the same license.

## Personnal note

Sure a powerfull agent can make it in few minutes. Anyway, Arioso is made with love.
