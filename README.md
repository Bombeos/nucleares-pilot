# Nucleares Pilot

**English** | [Français](README.fr.md)

An unofficial dashboard and autopilot for the game **Nucleares**, written in Rust (`eframe`/`egui`).
It reads the plant through the game's built-in web server and can take over the tedious jobs, one system
at a time. It is designed for the chemistry mode (boron and xenon).

Built with the help of Claude (AI).

![Overview of the pilot: output and demand, gauges, alerts, and one card per plant system](docs/images/overview.png)

## What it does

- **Dashboard**: output and demand, core, rods, pressurizer, condenser vacuum, alerts, and one page per
  plant system.
- **An OFF / TEST / AUTO switch for each system**: core (rods), production (turbines), steam generators,
  condenser, transformer and resistor banks, boron, primary pumps, pressurizer, safety. Everything is OFF
  each time you start the program.
- **TEST mode**: the pilot works out what it would do and shows it, without sending anything to the game.
- **Reactor start-up and shutdown** on your order, step by step, like in a real plant.
- **Several fuel cells**: from 1 to 9 cells in the core, new or worn, each with its own rods.
- **Component condition**: the wear of every component, in color, with what to do about it and how long is left.
- **Maintenance mode**: the whole plant, or a single loop while the others produce, brought to and held in the
  state the game requires for repairs, then put back into service.
- **Xenon forecast**: how high it will climb, and whether the rods will be enough.
- **A log** of every session, saved on your PC in `data/journaux/`.
- **In 15 languages**: English by default, to change at the top of the Settings page. Also in French, German,
  Spanish, Portuguese (Brazil), Italian, Dutch, Polish, Czech, Turkish, Russian, Ukrainian, Chinese (Simplified),
  Japanese and Korean.

![The three positions of the switch: OFF, TEST and AUTO](docs/images/off-test-auto.png)

| Reactor start-up | Xenon forecast |
|---|---|
| ![Core page during a reactor start-up](docs/images/reactor-start-up.png) | ![Boron and xenon page with the xenon forecast](docs/images/boron-xenon.png) |

The pictures show the simulated plant that comes with the source code.

You still have things to do: switch the pumps on, synchronize the generators, operate the manual valves.

## Before you use it

- This is a player's project, **still in development**. The settings were mostly tuned on a simulator and
  on one player's games: your plant may react differently.
- **Work on a copy of your save**, and start each system in TEST before switching it to AUTO.
- The **Esc** key turns everything OFF.
- Unofficial project, not affiliated with the developers of the game.

## Install and run (Windows)

1. Download the setup:
   **nucleares-pilot-setup** from the **[latest version](https://github.com/Bombeos/nucleares-pilot/releases/latest)**.
2. Run it. There is nothing else to install, and it does not ask for administrator rights. The setup is not
   signed, so Windows may show a blue "Windows protected your PC" window: click **More info**, then
   **Run anyway**.
3. In Nucleares, load your game and start the web server from the in-game tablet (T key, Status tab,
   port 8785).
4. Open **Nucleares Pilot** from the Start menu or the desktop.

When a new version is published, the pilot shows an update button at the top of its window: one click
downloads it and restarts, and your settings are kept. You do not need the setup again.

To remove it, use **Installed apps** in the Windows settings. It asks whether to delete your settings and logs
too.

## Learn more

The **[full guide](docs/GUIDE.md)** covers every system, the settings, the logs and how the code is
organized. It is also available [in French](docs/GUIDE.fr.md).

Want to change the code? The guide explains [how to compile the pilot](docs/GUIDE.md#compiling-the-pilot-yourself).

Found a problem, or have an idea? Open an issue on this repository and describe what the plant was doing.
The session log (`data/journaux/journal_<date>_<time>.jsonl.gz`) helps a lot.

The comments in the source code and the session logs are in French.

## License

The code is under the [MIT license](LICENSE). The embedded fonts and icons keep their own licenses: see
[LICENCES.txt](src/ui/fonts/LICENCES.txt).
