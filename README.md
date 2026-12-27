# Nucleares Pilot

An unofficial dashboard and autopilot for the game **Nucleares**, written in Rust (`eframe`/`egui`).
It reads the plant through the game's built-in web server and can take over the tedious jobs, one system
at a time. It is designed for the chemistry mode (boron and xenon).

## What it does

- **Dashboard**: output and demand, core, rods, pressurizer, condenser vacuum, alerts, and one page per
  plant system.
- **An OFF / TEST / AUTO switch for each system**: core (rods), production (turbines), steam generators,
  condenser, transformer and resistor banks, boron, primary pumps, pressurizer, safety. Everything is OFF
  each time you start the program.
- **TEST mode**: the pilot works out what it would do and shows it, without sending anything to the game.
- **Reactor start-up and shutdown** on your order, step by step, like in a real plant.
- **Xenon forecast**: how high it will climb, and whether the rods will be enough.
- **A log** of every session, saved on your PC in `data/journaux/`.

You still have things to do: switch the pumps on, synchronize the generators, operate the manual valves.

## Before you use it

- This is a player's project, **still in development**. The settings were mostly tuned on a simulator and
  on one player's games: your plant may react differently.
- **Work on a copy of your save**, and start each system in TEST before switching it to AUTO.
- The **Esc** key turns everything OFF.
- Unofficial project, not affiliated with the developers of the game.

## Install and run (Windows)

1. Create a folder for the pilot (for example in Documents), then download `nucleares-pilot.exe` from the
   [latest release](https://github.com/Bombeos/nucleares-pilot/releases/latest) and put it there.
2. In Nucleares, load your game and start the web server from the in-game tablet (T key, Status tab,
   port 8785).
3. Double-click `nucleares-pilot.exe`. The program is not signed, so Windows may show a warning the first
   time you open it.

The settings and logs are saved in a `data` folder next to the program. When a new version is published, the
pilot shows an update button at the top of its window: one click downloads it and restarts, and your settings
are kept.

### Compile it yourself

1. Install **Rust** from [rustup.rs](https://rustup.rs). If it offers to install the Visual Studio C++ tools,
   accept: they are needed to compile.
2. Download this repository: green **Code** button, then **Download ZIP**, and extract it.
3. Double-click `lancer.bat`. The first run takes several minutes to compile.

To watch the pilot work without the game, double-click `essai_faux_jeu.bat`: it compiles and starts a small
simulated plant with the pilot connected to it.

## Learn more

The **[full guide](docs/GUIDE.md)** covers every system, the settings, the logs and how the code is
organized. It is also available [in French](docs/GUIDE.fr.md).

Found a problem, or have an idea? Open an issue on this repository and describe what the plant was doing.
The session log (`data/journaux/journal_<date>_<time>.jsonl.gz`) helps a lot.

The program's interface and the comments in the source code are in French for now.

## License

The code is under the [MIT license](LICENSE). The embedded fonts and icons keep their own licenses: see
[LICENCES.txt](src/ui/fonts/LICENCES.txt).
