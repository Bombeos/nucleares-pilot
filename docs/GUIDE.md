# Nucleares Pilot: full guide

To install and start the pilot, see the [home page](../README.md). This guide is also available
[in French](GUIDE.fr.md).

A dashboard and autopilot for the game **Nucleares** (chemistry mode: boron + xenon), written in Rust
(`eframe`/`egui`). It talks to the game's built-in web server (`http://localhost:8785`).

## Status

| Step | What | Status |
|---|---|---|
| 1 | Telemetry: reads every variable, dark window | done and confirmed in the game |
| 2 | Generic PID + automation, OFF / TEST / AUTO switch per system, setpoints, alerts | **done, tested on the mock game, awaiting confirmation in the real game** |
| + | Upgraded components: the pilot measures the real effect of the pumps, turbines and boron and adapts its settings | **done, tested on the mock game, to be confirmed in the real game** |
| + | Full log of every session (all variables, pilot state, commands), to analyze and improve the settings | **done, tested on the mock game, to be tried in the real game** |
| + | Core driven by a learned model (ignition position, effect of boron, xenon and iodine): fast then fine start-up, no hunting and no power spike | **done, tested on the mock game, to be confirmed in the real game** |
| + | Loops in service (only one early in a game); SGs and condenser started in the order of the game's procedure (SG at 60%, retention tank at 45%, then vacuum pump) | **done, tested on the mock game, to be confirmed in the real game** |
| + | Plant capacity worked out from the game (generators, loops, banks, tank volumes): settings in % of that capacity, from the start to the end of a game | **done, tested on the mock game, to be confirmed in the real game** |
| + | Xenon forecast: how high it climbs, how soon, and whether the rods will be enough or boron will have to be filtered out | **done, checked against a log from December 22, to be tried in the real game** |
| + | Lasting as long as possible against xenon: boron level chosen by the pilot (before ignition, then at power) and lowest core heat | **done, tested on the mock game, to be tried in the real game** |
| + | One-click update: the pilot sees that its code has changed, recompiles itself and restarts in the same modes | **done, tested on the mock game, to be tried for real** |
| + | Update from GitHub: the installed pilot sees that a new version has been published, downloads it and restarts in the same modes | **done, tried for real with the mock game** |
| + | Maintenance mode: the whole plant, or a single loop while the others produce, brought to and held in the state the game requires for repairs | **done, tested on the mock game, to be tried in the real game** |
| + | Several fuel cells: 1 to 9 cells in the core, new or worn, each with its own rods | **done, tested on the mock game, to be tried in the real game** |

## Starting the program

1. Start Nucleares, load your game, and start the web server from the in-game tablet (T key, Status tab,
   port 8785 by default).
2. Open **Nucleares Pilot** from the Start menu or the desktop. If you work on the code, see
   [Compiling the pilot yourself](#compiling-the-pilot-yourself).

The dashboard opens without a console window. If the pilot cannot start or crashes, a message box says so
and the details are saved, with the date and time, in `data/erreurs.txt`.

### Where the setup puts things

The setup (`nucleares-pilot-setup-0.1.3.exe`, with the number of the version) installs the pilot for your Windows account only, by default in
`%LOCALAPPDATA%\Programs\Nucleares Pilot`. The `data` folder mentioned throughout this guide is inside it. The
pilot replaces its own program there when it updates, so the setup refuses the folders that Windows protects, such as
Program Files.

Running a newer setup over an existing installation keeps your settings. If the pilot is open, the setup asks you to
close it first: it never closes it for you, as it may be running the plant. Uninstalling (Windows settings,
**Installed apps**) asks whether to delete `data` too; answer No to find your settings again later.

## Updating the pilot

The running pilot shows a banner with an **"Update"** button:

- **installed pilot**: when a newer version is published on GitHub. It checks every hour. To check right away:
  **Settings**, "Updates" card, **"Check now"**. The time of the last check is kept from one start to the next: when
  opened again within the hour, the pilot waits for the rest of it, unless a newer version is waiting to be installed;
- **pilot compiled with `lancer.bat`**: when the code in the folder changes (it waits for 10 s without changes, so
  that all the files have time to arrive). It does not look at GitHub: get the new code first (`git pull`).

One click is enough:

1. it downloads or compiles the new version **while the pilot keeps running the plant**;
2. it closes and opens the new version at the same place on the screen, with the same systems in AUTO and
   TEST. The plant spends one or two seconds without a pilot and keeps its last setpoints; each automatic
   system then resumes smoothly from the game's values. A core shutdown or start-up in progress continues.

A download is only put in place if its SHA-256 fingerprint is the one given by GitHub and if the new program answers
with the right version number. The pilot sends nothing to GitHub apart from its own version number. Offline, it carries
on normally and asks again later.

What can happen:

- **The compilation or the download fails**: nothing changes, the open version carries on. The banner shows the
  error, which is also saved in `data/mise_a_jour.txt`. "Try again" starts over; another change in the code or
  another published version offers the update again.
- **A critical alert is active** when the new version is ready: it waits for the alert to end, one minute at
  most. "Restart now" does not wait.
- **The new version stops on an error at start-up**: the old one is started again in its place, and the error
  is saved in `data/erreurs.txt`.
- **A turbine has tripped, or the pilot is paused**: the turbines (or everything) stay OFF after the update,
  and the banner says so.

A normal start always begins with everything OFF. The old version stays next to the program, under the name
`nucleares-pilot-ancien.exe` (in `target\release` with `lancer.bat`), until the next update. With
`essai_faux_jeu.bat`, an update stops the mock game: run the file again.

### If the window closes or crashes

- **You close the window while the pilot is running the plant** (at least one system in AUTO and the game
  answering): it asks for confirmation. Esc or a click outside: it stays open. Closing the window a second time
  closes it without waiting for the answer.
- **The Windows display or the graphics driver crashes**: the pilot's window crashes with it, but the regulation
  goes on while the display comes back (the window stays frozen). After 3 s the pilot restarts by itself, at the
  same place and with the same systems in AUTO and TEST, as after an update; a banner says so, and the error is
  saved in `data/erreurs.txt`. If it crashes again, it gives the graphics card more time: 10 s, then 30 s.
- **The window crashes a 4th time within 10 minutes**: the regulation goes on without a window, and a Windows
  message offers to open the window again or to stop the pilot. Do not open a second pilot in the meantime: both
  would send orders to the plant.
- **To find out why it closed**: the last line of the full log (`"type":"fin"`) gives the reason (in French, like
  the rest of the log): update, crash, or window closed. In the last case it says whether the mouse was on the
  close button, elsewhere in the window or outside it (taskbar, another program). Without this line, the program was
  stopped abruptly.

### Publishing a new version

Pushing code to the `main` branch is enough: GitHub runs the tests, compiles the program, builds the setup, tries it
(install, start, uninstall) and publishes the next version (`.github/workflows/release.yml`). If any of this fails,
nothing is published. The first line of each commit becomes a line
in the release notes shown to players, so write it in English. The published program keeps its data in the `data`
folder, next to it.

A version contains two files: the setup, for players, and `update.bin`, the program alone, which installed pilots
download to update themselves.

Each version adds one to the last number: 0.1.1, 0.1.2, 0.1.3… For a big update, set the version to `0.2.0` in
`Cargo.toml` and run `cargo check` (it updates `Cargo.lock`) before pushing: the next ones will be 0.2.1, 0.2.2…

## Trying it safely with the mock game

This needs the source code and Rust: see [Compiling the pilot yourself](#compiling-the-pilot-yourself).

With your real game, TEST mode is enough to see what the pilot would do. To see it actually act without any
risk, double-click `essai_faux_jeu.bat`: it starts a small simulated plant (port 8786) with the pilot
connected to it. You can switch everything to AUTO. The mock game is **not** the physics of Nucleares: it is
there to check that everything works, not to tune the gains.

To try the "Start the reactor" button, start the mock game in cold shutdown with the `--arret` option (for
example `target\release\faux_jeu.exe --port 8786 --arret`), then the pilot with
`--url http://127.0.0.1:8786 --data-dir data\essai`. The `--arret-complet` option begins from a cold shutdown
like in a real game (condenser full of air with no vacuum, condenser pumps stopped, SGs empty) to try bringing
the condenser into service and filling the SGs.

To see the pilot adapt to **upgraded components**, add `--ameliore 2`: after 5 minutes of game time, every
component of the mock game has twice the effect (pumps, turbines, condenser, boron), and the rated capacity
of the pumps doubles. The "Upgraded components" card on the Settings page then shows the measured factors
rising to ×2.

To see a core with **several cells**, add `--cellules 95,88,80`: the fuel left (%) in each cell, from 1 to 9 cells.

In the mock game, a **simulated player** synchronizes on its own any generator that has stayed at 3,060 rpm
for 5 s, and takes it off the grid once its turbine is unloaded (below 8 MW for 20 s): that is what you will
do by hand in the real game.

## The screen

- **Menu on the left**: the overview, one page per plant system and Maintenance (see "Component condition"
  below), then Commands (the latest commands worked out), Variables (everything the game provides) and Settings (language, updates, game address, upgraded components, full
  log, command format). The green or orange dot to the right of a name means the system is in AUTO or in TEST; a
  triangle means it has an alert. The dot of Maintenance follows the wear: green, all is well; orange, maintenance is to
  be planned; red, it cannot wait any longer. In a narrow window (under 1,120 px), the menu only keeps its icons and the
  name appears on hover.
- **Overview**: output and demand (0 as long as the city expects no power) with their curve over the last
  10 minutes (values on hover), four dials
  (core, rods, pressurizer, condenser vacuum), the alerts, and one card per system with its three most useful
  readings. Clicking a card or an alert opens the page of that system.
- **System page**: its alerts, its detailed readings, what the pilot is doing, and its settings; "Advanced
  settings" holds the PID gains and the fine thresholds. They are greyed out: these values are already tuned for
  the game, and are best left alone. To change them anyway, tick "Edit these settings" at the top of the list;
  each page has its own box, unticked every time the pilot starts. Everything is saved in
  `data/reglages_pilote.json` (except the modes). In the rest of this guide, the "card" of a system means this page.
- **A three-position switch per system**, on its card and on its page, each one independent of the others:
  - **OFF**: the pilot is off for this system, you stay in control and it sends nothing. Everything goes back
    to OFF each time the program starts.
  - **TEST**: the pilot calculates as in AUTO and lists what it would do on the "Commands" page, without
    sending anything to the game. Handy for watching it in your real game.
  - **AUTO**: the pilot regulates and sends its commands.
- Going from TEST to AUTO is smooth: the pilot starts from the game's current values.
- **All OFF** (or the Esc key), at the top right of every page, cuts the pilot everywhere at once.
- **Colors**: ivory and champagne, all is normal; orange, keep an eye on it; red, deal with it right away.
  Green, orange and gray are also used for the AUTO, TEST and OFF modes.
- **Order of the systems**: core, production, SGs, condenser, substation (transformers and resistor banks),
  boron, primary pumps, then **pressurizer and safety (SCRAM), always last**. The cards are laid out in one to
  three columns depending on the width of the window.
- **A screen that does not jump**: on the overview, each area has a fixed size that depends only on the
  window, and the alerts scroll inside their frame. On a system page, when something gets shorter (text going
  from two lines back to one, a reading or an alert that disappears), its space is kept for 10 s before being
  released; when it gets longer, the space follows at once. A click, a key press or resizing the window closes
  up everything immediately.

### Language

The pilot starts in English. To change it, open **Settings** in the menu: the **"Language"** card is at the top of
the page, and the texts change right away. The choice is kept in `data/reglages_pilote.json`.

There are 15 languages: English, French, German, Spanish, Portuguese (Brazil), Italian, Dutch, Polish, Czech, Turkish,
Russian, Ukrainian, Chinese (Simplified), Japanese and Korean. Apart from French, players have not checked them yet: if
a sentence is wrong or sounds odd, the link in the "Language" card lets you report it. Russian, Ukrainian, Chinese,
Japanese and Korean are drawn with the fonts of Windows: a language whose font is missing on the PC cannot be picked.

The logs (`data/journaux/`, `coeur.csv`, `commandes.csv`) stay in French whatever the language, so that sessions
from different players can be compared.

### What the pilot can handle for you

| System | In AUTO |
|---|---|
| Core (rods) | Moves the rods (`RODS_ALL_POS_ORDERED`) like in a real plant: **start-up** and **shutdown** on your orders (buttons on the card, see below), and **in production** a PID holds the target temperature (350 °C by default) while the turbines draw the steam. The controllers ask for an amount of **heat** (`CORE_FACTOR`), which the **core model** translates into a rod position (see "Core model" below): boron, xenon and iodine are taken into account automatically. Against rod chatter and hunting: no move smaller than 0.1% (less at low power), no correction while the held temperature is within 0.3 °C of the setpoint, at least 3 s between two moves (except for a firm insertion), and twice the smallest move to change direction. While the temperature is held (within 1.5 °C of the setpoint), the rods make a few clear moves (about 0.4%) instead of many small ones, and wait to see the effect of the last one: when the game runs fast, it shows the new heat before the new rod position. A temperature that is too high for a single reading is ignored. Against power spikes (which produce xenon): the requested heat never rises by more than 0.25 per second, nor by more than 60% of the game's threshold in one move (threshold +0.5 per cycle on Normal difficulty, +0.2 above). The rods never go lower than just before the ignition position (any lower and they have no effect). |
| Boron | Follows the plant phase (see below), like in a real plant: **in shutdown**, it prepares, by continuous injection, the boron dose with which the core will last the longest; **during start-up**, it dilutes in small pulses as long as the rods are high (insertion < 20%) and the core is not heating, and stops as soon as it heats; **at power**, it brings the boron to the best level in small doses (see "Lasting as long as possible against xenon" below); if you untick that setting, or on Advanced difficulty, the shutdown dose is fixed (700 ppm by default) and the boron keeps the rods in the ideal range (30-40% insertion): small injections if they are too far in (> 60%), without waiting for the core to be stable (unless it is already cooling fast), small dilutions if they are too far out (< 20%), but only when the core has been stable for 1 min, which makes up for the xenon over the hours; **emergency boration**, in every phase except shutdown: continuous injection as soon as the core goes above the alarm (390 °C) without coming back down, or the rods are at their lowest and the core is still heating (more than 5 °C above the setpoint, or heating twice too fast), until things are back to normal; **during power reduction**, it does nothing, then restores the dose (reboration) once the rods are fully in. |
| SGs | Feeds each steam generator through its secondary pump (`COOLANT_SEC_CIRCULATION_PUMP_x_ORDERED_SPEED`), like in a real PWR (see "Steam generators" below): target level depending on the phase, three-element control (steam out, water in, level), low and high level backups, vents and drain. |
| Production | Runs the turbines like in a real plant (see "Turbines and production" below): steam is admitted only if the condenser has its vacuum, **run-up** to 3,060 rpm, then **you synchronize** the generator (synchroscope + breaker); after that the MSCV valves follow the grid demand (+2% margin) in a ramp, at the tightest 1% notch **above demand**, the bypass holds the SG pressure while giving up its share to the MSCV in advance, and on shutdown the load comes down before you open the breaker. Overspeed is monitored. |
| Condenser | Follows the phase, like in a real plant (see "Condenser" below): water make-up that keeps up with the filling of the SGs, circulation pump before the vacuum pump, vacuum made **before** the steam arrives and then held economically, steam ejectors, draining of the retention tank. |
| Transformer and resistor banks | Keeps the main switch of the banks and the switch of each bank on, and **re-arms** (off then on again) a bank that has stayed disconnected although its switch is on. Shows the maximum and current capacity of the resistors, what they absorb, each bank, the breakers and the estimated load of the transformers (see "Transformer and resistor banks" below). |

### Other systems

| System | In AUTO |
|---|---|
| Safety | Alarm at 390 °C. Inserts the rods in steps if the core goes above 400 °C, heats too fast, or if the game shows a temperature alarm for the core or its fuel (alarms from other equipment do not count). **Automatic SCRAM at 420 °C** (on by default, can be unticked on the core card). SG pump at full speed if an SG is running dry. Pressurizer relief valve on overpressure. Warns when the plant has neither a turbine nor the external supply. If "Safety" is OFF, the pilot never presses SCRAM: a red alert asks you to do it. |
| Pressurizer | The game already holds the pressure with its own thermostat. On top of that, on overpressure: spray valve, then vent valve, closed again afterwards. |
| Primary pumps | In production, sets the speed of each pump from the steam its turbine takes ("Automatic speed", on by default). The rest of the time, or with the box unticked, brings the pumps to the chosen speed (50%), in a gentle ramp. |

**Alerts** (game alarms, hot core, weak vacuum, levels, dry pumps…) are always shown, even when OFF.

### The plant phase

Shown first at the top of the window, worked out from the readings (even when everything is OFF):

| Phase | When |
|---|---|
| Shutdown | rods fully inserted |
| Start-up | rods coming out, core not yet at temperature (setpoint − 20 °C) |
| Power | core at temperature; "stable" after 1 min |
| Power reduction / shutting down | coming from power, the core has fallen 30 °C below the temperature it should have, rods not fully in yet. Raising the target temperature is not one: the core stays in power while it heats up, and the turbines keep their load |
| Maintenance, then Return to service | the whole plant is under maintenance: the current step is shown instead of the demand. Pulling the rods out to replace them does not count as a start-up |

The thresholds are set in "Advanced settings" on the boron card ("Phases" section). Boron, the core, the SGs
and the condenser use them.

### Core start-up and shutdown

Like in a real PWR, **you** decide when to start or stop: the pilot then runs the procedure. The core card
shows the current program and a button.

| Program | What the pilot does |
|---|---|
| Shutdown | Nothing: the rods stay in. **"▶ Start the reactor"** button. |
| Start-up and production | 1. **Checks** (in the game's order): at least one primary pump running; for each loop in service, secondary pump on and SG filled to 60%; condenser circulation pump running; boron dose ready if boron is in AUTO. 2. **Approach to criticality**: **fast** withdrawal until just before the ignition position predicted by the model (0.8% before, twice that until the model has learned something), then a **fine** approach (0.05% per second) while watching `CORE_FACTOR`; without `CORE_FACTOR`, 1% steps with 20 s of observation as before; if the rods reach their maximum without the core heating, boron (in AUTO) dilutes. 3. **Heat-up**: as soon as the core ignites, the rods hold a **heating rate** (0.25 °C/s ≈ 120 °C per game hour, adjustable), slowing down close to the target. 4. **Hold** (from the "power" phase, target − 20 °C, to follow the turbines as they take steam): PID on temperature; power follows what the turbines draw; at low power (hot core without turbines), the core stays lit at the minimum as long as it is no more than 4 °C above its target. **"⏹ Shut down"** button. |
| Shutdown in progress | 1. **Off the grid**: the rods hold the temperature while the turbines reduce their load, and the card tells you what only you can do (ask the city for the maintenance shutdown, check the external supply, open the breakers). 2. **Insertion of all the rods** at once, as soon as the last turbine is off the grid. **"▶ Cancel and resume production"** button; on the core page, **"Insert the rods without waiting"** skips step 1. |
| Cooldown | Rods inserted: primary pumps, condenser circulation and bypass **at 100%** (a pump stronger than its piping: at the speed that fills it), SGs kept at their level, until the game says the core is cold (`CORE_TEMP_RESIDUAL`, 55 °C). If the core stays lit with the rods fully in, boron finishes the shutdown (see below). Everything then goes back to its normal speed and the program returns to "Shutdown". Boron restores the shutdown dose. **"▶ Start the reactor"** button to start again before the end; on the core page, **"Stop cooling"** keeps the core hot. |

**Why this order.** It follows the game's own automatic shutdown:

- **Power for the pumps first, rods next.** The pumps run on the current of a turbine or on the **external
  supply** (a switch on the internal supply panel, which the API does not control). If you take the last turbine
  off the grid without it, the primary pumps collapse while the core is still lit (seen in the reference game:
  from 53 to 3% in a few seconds). So the **last turbine taken off the grid keeps its speed** and powers the plant
  as long as its SG is above 33 bar, long enough to insert the rods; as soon as the external supply gives power,
  it stops and leaves its steam to the bypass. If the plant has neither a turbine nor the
  external supply, Safety says so.
- **No slow cooling before the rods.** Cooling fast damages nothing in the game; a core that is left lit only
  keeps heating.
- **What cooling at full speed brings.** On normal difficulty, a core that is off loses its heat mostly by
  itself, but the SGs, soon hotter than the core, give it back. The bypass and the condenser circulation remove
  that heat; the speed of the primary pumps changes little. On advanced difficulty, the core loses almost
  nothing by itself: the pumps are what cools it. On the mock game set up like the reference game (normal
  difficulty), the core is cold 7 min after the rods instead of 10 with one loop, 12 instead of 19 with three.

**When the core stays lit with the rods fully in.** Worn rods no longer absorb all the heat of a new cell: the core
keeps heating a little and does not go below 55 °C. The pilot sees it from `CORE_FACTOR`, which does not drop to
zero. This is then one more step of the shutdown: it warns you and adds boron, 40 ppm at a time, just enough for the
core to become cold and stay cold (boron calms the heat, but does not put it out completely). If it heats up again
later, as the xenon goes away, it adds a little more. To really put it out: core in SHUTDOWN mode, raise the cell (the
game only allows it below 60 °C) and change its rods. Until then, keep a primary pump running; the game refuses
repairs as long as the core is lit. Your settings are respected: if the boron is not in AUTO, if the shutdown dose is
unticked or if the maximum boron is too low, the alert says what to change and how many ppm are needed. Without a
shutdown order, the pilot only warns. On advanced difficulty, where the core loses almost nothing by itself, boron
may not be enough: the alert says so.

**What the screen shows during a shutdown.** At the top of the window, on every page, "Shutdown in progress" and
what it is waiting for. When only you are missing, "your turn: open the breaker, turbine n" shows there in orange, and
the same request moves to the top of the alerts. It is the **turbine breaker** that has to be opened: cutting the line
to the city or a transformer shows "Disconnected from the grid" in the game, but the turbine stays coupled and the
rods wait. As long as the city still expects power, the screen says "Demand not followed"; after that, its demand goes
to 0.

**Demand at 0 as long as the city expects nothing.** The game always announces the usual demand (`POWER_DEMAND_MW`), even
when you have not asked the city for the start-up yet, after a granted shutdown, or during an outage of its grid. The pilot
knows whether it expects power from the diversion threshold of the resistor banks (`RES_DIVERT_SURPLUS_FROM_MW`): 0 when
it expects nothing, the demand otherwise. The screen then shows "Demand 0 MW", and the real demand comes back at the time
announced by the city, even if no turbine is on the grid yet.

- **Turbine ready too early**: the card tells you to ask the city for the start-up first. If you synchronize it anyway, it
  stays at its minimum load, because everything it produces goes to the resistor banks. It ramps up as soon as the city
  expects power.
- **Diversion to the banks set by hand**: this threshold no longer says anything about the city, and the game's demand is
  still shown and followed.

The forced cooldown can be unticked in "Advanced settings" (a core that is still hot restarts faster). The same
button exists after a SCRAM: **"Cool the core"** on the core page. The pilot never does it by itself. At the end, the
pressurizer heating, the pumps and the supply are up to you.

- When it takes over, the pilot keeps the state it finds: rods in → "Shutdown" (it starts nothing by itself);
  hot reactor → "Production".
- If you pull the rods out yourself while it is in shutdown, it treats that as a start-up and carries on
  from there (stepped approach, then limited heating).
- After a **SCRAM** (or rods inserted without its order), it goes to "Shutdown", warns you and **never
  restarts by itself**.
- An order given while the core is OFF is forgotten. In TEST, the procedure is calculated and logged, and
  nothing is sent.
- Settings: operating profile and start-up profile on the card; speeds of each profile, alarm temperatures, tolerated deviations, cooldown once the rods are inserted,
  heating rate and temperature corrections (PID), whether primary pumps are required, whether filled SGs and condenser circulation are required,
  and the core model in "Advanced settings".

#### Start-up profiles

On the core card, **Start-up profile**: **Slow**, **Medium** or **Fast** (saved with the settings; Slow by
default). You can change the profile at any time, even during a heat-up.

| Profile | Fine approach | Heating rate | Dilution during start-up | 20 → 350 °C (simulator, from the "Start" order to the target) |
|---|---|---|---|---|
| Slow | 0.05%/s | 0.25 °C/s | one pulse every 60 s | ≈ 23 min |
| Medium | 0.10%/s | 0.50 °C/s | 45 s wait | ≈ 12 min |
| Fast | 0.15%/s | 0.75 °C/s | 30 s wait | ≈ 8.5 min |

- These values can be changed profile by profile in "Advanced settings" ("Heating profiles" table): changing one
  does not change the others.
- The heating of Medium and Fast is capped at 40% of the safety insertion threshold (0.8 °C/s for 2 °C/s), or at
  the rate of Slow if you have set it higher.
- What **does not change**, on purpose: the limit on how fast the requested heat rises (no power spike, so no
  surplus of iodine and then xenon), the safety thresholds, the shutdown boron dose (boron does not move the
  ignition position, it only changes the heat per % of rod travel) and everything once at power (hold, boron in
  its range, shutdown).

### Component condition

The **"Maintenance"** page of the menu shows every component of the plant: its wear, its integrity, and on the right what
to do about it, why, how long is left, what the game reports about it, and what is still missing for the game to accept
its repair. The figure changes color at the limits marked on its bar:

| Component | Orange: plan it | Red: do not wait | Above the red limit, in the game |
|---|---|---|---|
| Primary pumps, circulation pump | 50% wear | 70% | a breakdown can stop them at any time |
| Pressurizer heaters | 50% | 70% | they get damaged continuously: destroyed in ≈ 167 h of game time |
| Vacuum pump | 30% | 50% | it gets damaged continuously: destroyed in ≈ 83 h of game time |
| Ejectors | 30% | 50% | they get damaged continuously: destroyed in ≈ 17 h of game time |
| Ion column | 80% | 95% | its resin is full, boron is no longer filtered |
| Control rods | 2.4% | 3.8% | fully in, they no longer put out a new cell |
| All the others | 50% | 90% | wear damages their integrity |
| Integrity (all) | under 90% | under 50% | leaks, less flow or less power |
| Integrity of the core | under 98% | under 95% | it lets its radioactivity out |

- **This is advice**: the pilot says whether to stop the whole plant, a single loop, or nothing at all, and shows an alert
  for every component in red. It never shuts the plant down by itself because of wear.
- **The wear dates from the last analysis**: the game only measures it during a "Preventive Maintenance Analysis", which
  you ask AO for. Between two analyses the figures do not move. The page says when they were taken, in orange once
  they are a game day old.
- **The time left** ("≈ 8 h of game time before 50% wear") is measured from one analysis to the next: it shows up from the
  second one the pilot knows of.
- **Control rods**: the game does not give their wear anywhere, so the pilot reads it in the save of the current game, on
  this PC. They lose ≈ 0.6% per day of operation and cannot be repaired, only replaced. The web server only gives how many
  rods are in the core: when you take them out, the pilot forgets the old ones at once, and reads the wear of the new ones
  at the next save (yours, or the automatic one at midnight).
- **Tablet filter**: when the maintenance report of the game is set to show dangers only, the pilot only receives the
  components to repair. The page says so.
- **Titles of the report**: the pilot recognizes each part of the game's report by its title, in the seven languages of the
  game, before and after its version 2.2.26.230, which renamed some. If an update renames others, the page lists the
  titles it does not know and marks their components "condition unknown", never "nothing to repair".
- The game accepts maintenance above 10% wear.

### Maintenance mode

The game only lets you repair or replace a component in a precise state: cold core, stopped pump, closed valves… and the
repair fails if that state changes along the way. The **"Maintenance"** page of the menu brings the plant to that state,
holds it there for as long as you want, then puts back into service what the pilot stopped. You choose the **whole
plant** or a **single loop**; a confirmation says what is going to happen, and the systems concerned go to AUTO.

| Step | Whole plant | Single loop |
|---|---|---|
| 1. Shutdown | The core shuts down and cools with its own procedure (see "Core start-up and shutdown"); **you take the turbines off the grid** once they are unloaded. Nothing else stops until the core is cold. | The turbine unloads while the others take over, then **you open its breaker**. The core stays lit. |
| 2. Securing | Core in SHUTDOWN mode, then the vacuum and make-up, boron, turbines, SG pumps and circulation stop, with **the primary pumps last**; then the SG valves close, the resistor banks are disconnected, and the **circuits are emptied** (see below). | Admission closed, primary pump slowed down gently (0.5% per second), SG pump stopped, SG isolated from the core and the condenser, remaining steam sent to the condenser, then its turbine and its SG are emptied. |
| 3. Ready | "Ready, you can repair and replace", even while the circuits finish emptying. The pilot keeps everything stopped. | The same, for this loop only. |
| 4. **Return to service** | Vents and drains closed, valves put back as they were, **circuits filled**, rods checked fully inserted, core in NOMINAL mode, banks reconnected, SG pumps then primary pumps restarted, boron put back. The core stays shut down: you then start it from its page. | The SG fills up, its primary pump restarts gently, then the turbine runs up and you synchronize it. |

- **How long**: on the mock game tuned to the reference game, the whole plant is ready 17 game minutes after full
  power. You can **cancel the maintenance** as long as step 2 has not started.
- **A single loop is refused** if no other turbine is on the grid (the last one powers the plant), if no other loop is
  cooling the core, or if it is not built. The page says why.
- **Every step is shown**, with what is waiting for you (in orange, and as an alert on every page). A system put back to
  OFF is no longer commanded: its step is yours.
- **Emptying the circuits** (option on by default, untick it before step 2 to keep the water): once everything is
  stopped, the pilot opens the turbine vents, the SG and condenser drains, the core vent, the core drain ("RCV Valve") and
  the drain of its storage tank (CST). It **closes each valve as soon as what it drains reads 0**: the water of the SG, the
  condenser, the core or the CST; for a turbine, its speed at 0 and its steam at 1 bar. A valve whose circuit is already
  empty does not open. What it means:
  - **you can repair without waiting**: the game does not require the water to be gone. At ×1 speed, emptying everything
    takes about 45 minutes, mostly for the core and the CST, which the game drains at 100 liters per second;
  - the **core empties last**, once its fuel no longer heats up: 30 game minutes after it went out, 2 h in advanced
    difficulty, or at once if the fuel is raised. Right after its launch, the pilot does not know how long the core has
    been out: it counts from there;
  - the core water goes through the CST, which empties after it. Untick "Also empty the core water reserve (CST)" to keep
    it: the return to service is about ten minutes shorter at ×1 speed.
- **Return to service** fills what was emptied, in this order:
  1. drain valves closed;
  2. CST filled from the external reservoir by the internal freight pump: valve M03 open, M01 and M02 closed, then put back
     as they were. If the external reservoir does not hold enough water, its own pump fills it too;
  3. core filled from the CST **up to about 2300 on the game's core vessel gauge** (110,350 L), to leave room for the boric
     acid, and condenser by its make-up at the same time;
  4. fuel lowered again, if it had been raised: **the rods go down from the start, the pilot checks that they are fully inserted,
     and no cell goes down before that**;
  5. SG pumps then primary pumps restarted;
  6. **"You can restart the core"** (about 25 minutes at ×1 speed, 15 if the CST was kept): the automatic controls fill the
     SGs and put back the boron that left with the core water, and the CST finishes filling;
  7. **core vessel brought back between 2300 and 2350 on the game's gauge**, whether or not the circuits were drained. Too
     high (the game fills it to 2428 when it repairs it), the pilot opens the RCV Valve: the excess goes to the CST, at 100
     litres per second. If the CST is full, it opens the CST drain too. Too low (the primary pumps fill their loops), the core
     pump adds some, as long as you have not restarted the core. Each time it waits until the level is stable, and it no
     longer drains anything once the core is above 130 °C.

  Meanwhile, it **fills the core pool**, if it was drained to open the hatches. Close all its hatches and gates first: the
  game does not let its pump run otherwise. An empty pool takes about 6 minutes at ×1 speed, and the water comes from its own
  reserve (150,000 L), not from the CST. The pilot knows it is full when its
  reserve stops going down, and then stops the pump. It fills it completely, because an overheating core takes damage twice
  as fast under an empty pool.

  **Each pump waits until the tank it draws from holds enough water**, instead of stopping and starting again: the core pump
  starts once the CST holds everything the core is missing. The step then shows the volume reached and the volume needed. A
  pump running dry, or into a full tank, wears out in the game.

  **The core pump keeps pouring for several seconds after it is switched off** (2,400 L at ×1 speed, about 1,500 L at ×4): the
  pilot switches it off early. While you sleep, the game runs too fast to stop it in time: it waits until you wake up. If you
  fall asleep while it is already running, the pilot switches it off, the core goes past 2350 and the excess is drained when you wake up. The pool
  pump also waits until you wake up: it would run dry once the pool is full. The condenser pump waits 30 s more, and if you
  fell asleep while it was running, the pilot drains the excess.

  The pilot tells you what to do when it cannot fill a tank itself: CST or external reservoir that does not rise, freight
  pump switched on but not turning, condenser empty while its system is OFF, no boric acid left to put the boron back, a
  hatch left open or the pool reserve almost empty. Closing the pilot stops the filling pumps it had started.
- **Five other options**, off by default because the game does not require them: lower the pressure of the primary
  circuit, drain only the steam generators (not needed with the previous option), raise the fuel, raise the rods to replace
  them, drain the core pool to 50%. Choose them before step 2, except the last three, which stay available until the return to service. Draining the steam
  generators also works for a single loop, the others are for the whole plant.
- **Replacing a fuel cell**: tick "Raise the fuel" and **"Drain the core pool to 50%"**. The cell rises even with a full pool,
  but the game only opens its hatch once the pool is half empty. The pilot sends the water back to the reserve of the pool and
  stops the pump a little below 50% (about three and a half minutes at ×1 speed), while the rest shuts down. You then open the
  hatch and replace the cell with the crane. If the game fills the pool while repairing the core, the pilot drains it again.
  Without this option, the pool stays full. If you sleep, the pump waits until you wake up.
- **Replacing the rods**: tick **"Raise the rods to replace them"**. The pilot raises all the fuel first, then the rods all the
  way up (about 2 minutes at ×1 speed). The order matters: in the game, a cell left in the core lights up again as soon as its
  rods come out, even in SHUTDOWN mode. You then replace the rods with the crane; the pilot sends them nothing more, because a
  running rod motor gets damaged if the crane works on it. The new rods stay up: "Return to service" lowers them, checks that
  they are fully inserted, and only then lowers the fuel. If a bank does not move, the pilot asks you to switch it on at the rod
  panel and keeps the fuel up.
- **Monitoring**: if the core heats up during maintenance, an alert says so. If rods come out while their cell is in the core, an
  alert says so and the pilot pushes them back in (Rods system on AUTO). Safety is not suspended.
- **Updating the pilot** during maintenance does not interrupt it. If you close the program during maintenance, the page
  recognizes a plant left stopped when you come back and offers to put it back into service.

**What the pilot cannot do**, because the game's API does not allow it:

- start and pay for a repair or a replacement (on the in-game tablet);
- connect the **external supply**, to be done before the shutdown: without a turbine, only it runs the pumps;
- ask the city for a **maintenance shutdown** (communications center). Without it, the game withdraws a license after
  12 game hours without supplying energy; the pilot warns you from 9 hours;
- open and close the turbine breakers, and switch on a pump whose switch is off;
- turn off the pressurizer heating and thermostat, disconnect a transformer, stop a diesel generator;
- open the hatches and take the fuel out with the crane.

### Core model

From the game's code (read-only) and a log from 2026-12-17: the heat of the core (`CORE_FACTOR`) is about
**slope × (1 − ppm/3500) × xenon factor × iodine factor × (withdrawal − ignition position)**, and zero below
the ignition position. In the reference game, the core ignites at **96.46% insertion whatever the boron**:
boron only changes the strength of the rods (0.73 of `CORE_FACTOR` per % at 705 ppm, 0.91 without boron). On
Normal difficulty (`GAME_DIFFICULTY` 1), xenon weighs 1.25 and iodine 0.5.

As it runs, the pilot learns the ignition position and the slope (averages over readings where the rods are
still), records each ignition (date, boron, xenon, iodine, position) and keeps everything in
`data/modele_coeur.json`. On the next start-up, the fast withdrawal goes straight to near the right position.
The core card shows "The core ignites at", the sensitivity of the rods and the last ignition; "Forget the
learned model" (advanced settings) goes back to the game's values. These figures are those of a core with a single
new cell; with other cells, see below.

**Rods in their ideal range** (boron level chosen by the pilot unticked, or Advanced difficulty; this paragraph and the next
one). Boron and rods work together: the boron card shows how much boron it would take to bring the rods back to the
middle of the ideal range (calculated by the model). At power, the boron pulses are longer when the rods are
far from the range (up to 6 times), because in the game, moving rods from 35 to 65% withdrawal takes hundreds
of ppm. No injection at low power: the pilot calculates (core model, without xenon or iodine) the boron it
would take to bring the rods back to the edge of the ideal range (40% insertion by default); if it is above
the configured maximum (3,000 ppm), it does not inject and the card explains why ("it would take ≈ 3,260
ppm…"). This criterion comes from the heat your plant asks of the core, not from a fixed threshold: it works
the same with a single basic turbine or with a fully upgraded plant, and it does not flip as boron or xenon
rise. As soon as demand is high enough again, boron resumes by itself.

**Rising xenon**: xenon makes the rods come out by itself. While it is rising (by more than 0.05% of its value
per minute, measured live), the pilot does not inject boron, at any power: it would have to be removed later.
If the rods go below 20% insertion, it dilutes to bring them back into the range. Emergency boration (core too
hot) never waits.

**Xenon forecast** (boron card, even when OFF, and the "Boron and xenon" card on the overview): as soon as the
heat of the core is stable (1 min), the pilot calculates where the xenon is heading if demand and boron do not
change, and recalculates every 10 s.

- "Xenon forecast": how high it will climb and how soon, in game hours and in real time at the current game
  speed. After a shutdown: the peak, then the decline.
- "Rod forecast": the furthest-out position to come. Either the rods will be enough, or they will go below 20%
  insertion (the dilution threshold), with the delay and the boron to aim for, or filtering would not be
  enough and the core target temperature will have to be lowered, or a shutdown planned. When the pilot chooses the boron
  level: the time before the rods reach the end of their travel, and the best boron level.
- "Forecast check": the rise predicted one game hour earlier, compared with the measured rise.

If filtering is expected within 24 h of game time, an alert says so: time enough to switch on the boron
filter pump and open the ion column valves by hand (chemistry room), or to put the Boron card back to AUTO. The real position of the
rods triggers dilution, not the forecast; only the boron level chosen by the pilot relies on it.

The iodine and xenon laws come from the game's code and from logs of real games (December 17 to 28). On the one from December 22, at
constant boron, the calculation matches the xenon to within 0.4 points and the rods to within 1%, up to 7 h of
game time later. At CORE_FACTOR ≈ 3.7 (20 MW grid) and 2,447 ppm, it gives about 57% xenon, nearly reached
after some thirty game hours, with the rods around 29% insertion. Beyond the power levels seen in those logs
(CORE_FACTOR ≈ 5), the card says that it cannot forecast, and the boron keeps the rods in their ideal range. Worth knowing: in the game, less boron means more
xenon later, so filtering too much ends up pushing the rods out again; the suggested amount takes this into
account (boron never goes down more than necessary).

### Lasting as long as possible against xenon

Over time, xenon takes heat away from the core, the fuel wears out, and the rods come out to make up for it. When they reach
the end of their travel, the core cools down. Two settings, ticked by default, put that moment off (Normal difficulty or
easier; on Advanced, boron has no effect on xenon and nothing changes).

**Boron level chosen by the pilot** (boron page, "Settings"). Boron takes a little heat away, but it also slows the production
of iodine and xenon, which take away far more. From the current iodine, xenon, fuel and heat, the pilot works out the level at
which the rods take the longest to reach the end of their travel: often between 1,500 and 1,900 ppm.

- **In shutdown**, it prepares this dose before ignition. With a clean core, the dose is larger; if xenon is left, it is
  limited to what the rods can make up for right away.
- **At power**, it recalculates every minute and corrects in small doses followed by a wait, only if the gain is worth it (at
  least 3% and 2 game hours, 10% to go back the other way). It waits if the core is too cold or not stable.
- The rods then no longer have an ideal range: they go where they need to, all the way out.

**Lowest heat** (core page, "Settings"). The game keeps the core temperature still over a whole range of heat: at 350 °C,
`CORE_FACTOR` can go from about 3.4 to 3.9 without the temperature moving. Yet iodine and xenon depend only on this heat. So the
pilot lowers it gently until the temperature starts to give way (a few tenths of a degree), goes back up just above that point
and stays there; it checks again from time to time. Each check costs a little temperature, which does not come back by itself:
as soon as the core is more than 0.5 °C below the setpoint, the pilot heats it back up to it with a few large rod movements,
then returns to the lowest heat. The temperature therefore stays within about 0.5 °C of the setpoint, up to 1 °C right after
such a return; more than 1.5 °C below it, the usual controller takes over.

On the mock game set up like the author's game (clean core, 732 ppm, low demand), the previous way of running loses the
temperature after 3 and a half game days; with these two settings, 29% insertion is left after 7 days. This is a calculation:
the real time depends on your demand, your temperature and your fuel.

**Operating profile** (core page, "Settings", Normal by default). It says what the pilot aims for in production:

| Profile | Core temperature | Steam in reserve |
|---|---|---|
| **Eco** | the lowest that is enough for the turbines, from 320 °C to the temperature you set | 10% of bypass |
| **Normal** | the one you set (350 °C), unchanged | 10% of bypass, primary pumps slowed down when demand is low |
| **Power** | the one you set, unchanged | 25% of bypass, primary pumps never below the speed you set |

In all three profiles, the speed of the primary pumps then adjusts the steam (see "Automatic speed of the primary pumps" below).
With that box unticked, Normal and Power are the same.

Power does not run any hotter: around 361 °C (355 °C on advanced difficulty), the core pressure is such that the game calls for an
emergency shutdown. The "Operational level" panel in the game only looks at the core temperature: Low below 324 °C, Normal up to
385 °C, Excess above. It is a display, with no effect found in the game's code; when demand is low, Eco goes down to 320 °C, so to
Low. This minimum is in the advanced settings: 325 °C to stay in Normal.

**Normal or Power?** The core is at the same temperature; the primary pumps make the difference. In Normal, they go just fast enough
for the turbine and a 10% reserve: less steam to the condenser, less wear. In Power, they keep a 25% reserve and never go below the
speed you set: more steam ready when demand jumps, but they wear out faster. Below the buttons, the core page says what the selected
profile does; hover over another profile to compare. On the mock game set up like the author's game, one turbine:

| Output | Normal | Power |
|---|---|---|
| 30 MW | pump at 25%, bypass at 32% | pump at 50%, bypass at 70% |
| 140 MW | pump at 25%, bypass at 14% | pump at 50%, bypass at 52% |
| 370 MW | pump at 50%, bypass at 12% | pump at 60%, bypass at 29% |

In these runs, output rises just as fast in both profiles: the reserve of Power is a margin, it saves no time as long as Normal
keeps up.

**The Eco profile in detail.** At 350 °C, a single SG makes far more steam than a low demand needs: in the author's game, with the
primary pump at 50%, the bypass was open at 70% and sent that steam to the condenser to produce 30 MW. The steam of an SG follows
the gap between the core temperature and that of its water (281 °C at 65 bar). So the pilot picks the lowest temperature that is
enough, in steps of 5 °C:

- the core starts up at the lowest one (320 °C) and only goes higher if the turbines, once loaded, run short of steam, or if the
  SGs do not have the pressure needed to start them;
- it counts the steam each turbine needs for the target output, plus the reserve, which is used right away when demand goes up;
- it heats the core up as soon as half of this reserve is missing, or if the pressure of an SG drops; it only cools it down after
  5 minutes of excess steam (at normal speed), so that the rods do not move all the time;
- condenser too hot or losing its vacuum: no more reserve, it gets as little steam as possible;
- during the Total demand, the core goes to the temperature you set; while you sleep, it does not go down.

The "Adaptive temperature" line of the card says what the pilot is doing and why. On the mock game set up like this game, the core
goes down to 320 °C for 30 MW and the bypass goes from 70% to 36% with the pump held at 50%, 15% with the automatic speed; at
300 MW it goes back up to 335 °C, and output rises as fast as if the core had stayed at 350 °C. The temperature is chosen for
primary pumps at the speed you set, not at their speed of the moment: the two settings do not chase each other.

Before, the core first went up to the temperature you set, then came back down. In the author's game of December 31 (two loops), at
350 °C, the SGs climbed to 80 bar, before and after going on the grid, and the pilot had to open their vents 9 times in 8 minutes; at
320 °C, the same 158 MW, and up to 241 MW, held at 65 bar.

**Automatic speed of the primary pumps** (primary pumps page, "Settings", on by default). The steam of an SG follows the flow of
its primary pump (measured in the author's logs, from 250 to 750 L/min), and the wear of a pump follows its speed. In production, for
each loop whose turbine is loaded, the pilot picks the lowest speed that gives the steam of the turbine and the reserve of the
profile, in steps of 5% (less for a large pump):

- it speeds up after 5 s when steam is missing, without waiting for the core; it only slows down after 5 minutes of excess steam,
  gently (0.1% per second), so that the core keeps its temperature with few rod movements;
- it does not go below 300 L/min, or 25% for a small pump, nor below 10% (advanced settings; 12% on advanced difficulty): the game
  calls for an emergency shutdown if no primary pump reaches 7.5% (10% on advanced difficulty). A damaged pump runs slower than
  asked: the pilot asks it for more;
- it does not go above what the piping lets through (table below);
- it does not speed up if the SG pump is already flat out or if the SG is short of water: more steam would empty it;
- Power profile, Total demand, or core more than 10 °C too hot: never below the speed you set;
- outside production, or 30 s after a turbine goes off the grid: back to the speed you set, without going above the one that fills
  the piping. While you sleep, no slowing down.

**Upgraded primary pumps.** The pilot reads in the game the flow of each pump, upgrades included, and what the piping of its loop lets
through: 1,000 L/min, 1,200 with a fully upgraded steam generator. Beyond that, running faster brings no more flow and wears the pump:

| Primary pump | Flow flat out | 1,000 L/min reached at |
|---|---|---|
| Class A, original / fully upgraded | 1,000 / 1,500 L/min | 100% / 67% |
| Class B | 1,500 / 2,250 L/min | 67% / 45% |
| Class C | 3,000 / 4,500 L/min | 34% / 23% |

So with 50% set, a 4,500 L/min pump runs at 23% at most: same flow, half the wear. The speed you set stays yours: lower it and the
pilot follows. For the pilot to apply it as it is whatever the pump, untick "Automatic speed".

The "Automatic speed" lines of the card say what the pilot is doing and why. On the mock game set up like the author's game, at 30 MW
and 350 °C, the pump goes from 50 to 25% and the bypass from 70 to 33%, with the core within 1 °C; from 30 to 300 MW, output rises as
fast as with the pump at 50%. With a 4,500 L/min pump, the bypass goes from 90 to 40%. In the author's game, a 1,500 L/min pump went
down to 20% this way (300 L/min) and the bypass from 79 to 27%.

When even the best boron level is no longer enough, an alert says so one game day ahead: plan a shutdown. A new cell gives some
margin back, and in the game's code, repairing the core (maintenance) resets iodine and xenon to zero.

### Several fuel cells

The core has 9 bays. Each one takes a fuel cell and its own bank of 8 rods. The pilot reads every cell (fuel left,
temperature, position of its rods) and works out the heat of the whole core, from the game's code:

- **the more cells, the more sensitive the rods**: with N identical cells, the core ignites at the same position, but
  each % of rods changes the heat N times as much. So the pilot takes steps N times smaller and approaches ignition more
  gently;
- **a worn cell ignites later**, with its rods further out;
- what the pilot has learned (the effect of a rod, the heat of a cell) holds for any number of cells: it has nothing to
  learn again when you add one;
- **when a cell arrives or leaves while running**, it works out the rod position again. If there is too much heat, it
  inserts the rods at once to keep the same heat; the temperature may drop for a while. If there is too little, it
  withdraws them gently, as usual.

The core page shows the 9 bays, laid out as on the game's power map (9 2 3, 8 1 4, 7 6 5).

Two things are left to you, because the game's API does not allow them:

- **install the rods** of a cell before lowering it. Without rods it heats at full power, even after a SCRAM, and only
  boron slows it down: the pilot raises a critical alert and refuses to start the core. A cell without rods that is still
  raised is reported too;
- **switch on the rod bank** of each cell at the rod panel. A bank that is not switched on does not obey the pilot: if its
  rods do not follow the others, the pilot says so, and refuses to start if they are further out than the others.

Worth knowing: more cells give more heat, but the output is still limited by the loops, the turbines and the
generators. The pilot follows demand in the same way.

### Plant capacity (everything adapts)

As a game goes on, the plant grows (loops, turbines, upgrades) and the city asks for more. The pilot **works
out the plant's capacity from what the game reports**, at every reading, and scales its settings to it: they
are in **% of that capacity**, not in fixed MW. The same behavior suits a new game with a single basic turbine
and a fully upgraded plant.

- **Installed power** (what the turbines can produce): `POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW`, the sum of the
  installed generators: 400 MW per basic generator, more if it is upgraded. The inventory of the game
  (`INVENTORY_HTML`) gives each generator. `POWER_MAX_THEORETICAL_FINAL_PLANT_OUTPUT_MW` gives the complete plant
  (1,200 MW).
- **Transformers** (what can go out to the grid, a separate limit): their number and the capacity of **each one**,
  upgrades included, from the inventory of the game, reread every 30 s. The game reduces the capacity of a worn
  transformer: its integrity comes from the maintenance report. A 400 MW generator with a single 150 MW
  transformer must not send more than 150 MW to the grid.
- **Loops** installed and in service, generators **on the grid**, city **demand**, and the measured **capacity
  of one resistor bank** (`RES_ABSORPTION_CAPACITY_MW` ÷ connected banks, once stable for 5 s). The capacity of
  each bank built comes from the inventory too.
- **Tank volumes** (SGs, condenser, retention tank): read from `VALVE_PANEL_JSON` (`"Volume": [current, max]`).
  The capacities in the settings are now only a fallback.
- What follows from it: load ramp in **% of the generator per second** (0.5%/s, i.e. 2 MW/s for 400 MW), rise
  of Total demand in **% of the generators on the grid per second** (0.25%/s), then down at 2%/s; MSCV notch
  thresholds, load loss (5% torque), generator drop-out, output deviation and the plant's own consumption, all
  relative to the generator; feedforward of the SG level in **% of steam** (full at 25%).
- **"Capacity"** line on the Production card: installed power, loops, generators on the grid and their
  maximum, transformers and what they can carry. If demand goes above 90% of what the generators on the grid can deliver (for 30 s), an alert says
  what to do: synchronize the turbine that is spinning, bring a loop into service, tick its box under "Turbines in service", or, if
  everything is already on the grid, add a turbine or upgrade the generators. The "Minimum load" line suggests
  taking a turbine off the grid when demand is too low for several.
- **Still set by hand**: no capacity. The "(fallback)" settings are only used if the game does not give its
  inventory. What stays yours: the operating temperatures and pressures (they do not depend on the size of the
  plant), the alert thresholds, and the speed of the primary pumps outside production.

### Loops in service

A game starts with **a single loop** (primary pump, SG, secondary pump, turbine); the others come later. The
pilot only runs the loops **in service**, that is, those where it sees, in this order: the primary pump on, the
secondary pump on, the turbine spinning, or the SG under pressure (more than 5 bar). A loop stays in service
for 30 s after everything in it has stopped, so as not to jump on a glitch. The other loops are shown as "loop
not in service" and receive **no command** (neither SG nor turbine), except 1% for a primary pump found at 0% (see
below).

- **The pump switches are yours.** In the game, the API sets the speed of the primary and secondary pumps but
  cannot switch them on: on the circulation pump panel, switch on the primary pump **and** the secondary pump
  of the loop you are using. If a pump in a loop in service is stopped, the card says why (switch, no power,
  under construction, maintenance, destroyed, flooded), according to the game's pump panel.
- **Primary pump switched on but at 0%** (a new or replaced one, for example): the game says it is stopped, as if its
  switch were off. With the primary pumps in AUTO, the pilot asks it for 1%: if it starts, the pilot brings it to its
  speed; if not, it asks you to switch it on. To keep a pump stopped, turn its switch off or set the element to OFF.
- **"Low SG volume" alarm on an unused loop**: the game raises it for **every** installed SG holding less than
  750 L as soon as the core is critical, even if it is not used. The pilot explains it as information; to clear
  it, switch on the secondary pump of that loop for a while (the pilot then fills it to 65%).

### Steam generators

Based on the game's start-up procedure and supervisor (normal band 60-70%, 65% target, danger below 55% and
above 75%). The SG water comes from the condenser through the **secondary pumps**: those are what the pilot
controls. It never touches `FREIGHT_PUMP_FEEDWATER`, which is the charging pump of the **primary circuit**.

| Phase | Target level | What the pilot does |
|---|---|---|
| Shutdown | 65% | Fills (pump limited to 60%): the SG must be at **60% at least before the reactor starts**. Does not touch the vents. |
| Start-up | 62% | A little lower, because the water swells when steam leaves for the turbines. Closes the vents. |
| Power | 65% | Three-element control: the pump follows the steam flow, the PID corrects the level. The pump does not go below 5% while steam is leaving. |
| Power reduction | 67% | A little higher, because the water shrinks when the steam is cut. |

- **Secondary pump stopped** in a loop in service: an alert (critical if the core is hot and the SG is below
  60%), with the reason, and the reactor start-up waits. The pilot already sets the speed: as soon as you
  switch it on, the SG fills.
- **Three-element control**: the pilot learns by itself how much water 1% of pump speed gives
  (`STEAM_GEN_x_INLET` / speed), then sets the pump so that as much water comes in as steam goes out
  (`STEAM_GEN_x_OUTLET`). The PID on the level then only makes corrections. At low steam flow (< 15% of pump
  speed), it goes back to the level alone, like a real plant at low load.
- **Backups**: below 55% (hot plant), the pump gradually rises to 100%; above 75%, it is reduced down to a stop.
- **Vents** (`STEAM_GEN_x_VENT_SWITCH`): closed during start-up and at power; opened by the pilot only on
  overpressure (above 80 bar), closed again below 70 bar. Reference pressure 60 bar.
- **"High pressure" alert**: above 80 bar at power (adjustable). The game's dial is green up to about 72 bar and
  red from 96, the game's own alarm rings at 100 bar and the SG gets damaged above 105. Before December 29, it
  came up from 70 bar; an old saved threshold is replaced once with 80 bar.
- **Drain** (`VALVULA_DRAIN_EVA01..03`): opened if the level goes above 82%, closed again below 72%.
- **Loop valves** (`VALVULA_SALIDA_CONDENSADOR_0x` / `VALVULA_ENTRADA_CONDENSADOR_0x`, motorized): opened if
  they are closed, as the game does (can be unticked).
- In TEST, nothing is sent. When switched OFF, the pilot closes the vents and drains it had opened. If an SG in
  a loop in service runs dry while the core is hot, safety (in AUTO) puts its pump at full speed, even if the
  SGs are OFF.
- The old saved settings for the levels (45/50/55%) and limits (30/70%) are replaced once by these new values.

### Condenser

In the order of the game's start-up procedure (read from its code):

1. **Water**: the make-up (`FREIGHT_PUMP_CONDENSER_SWITCH`, on/off only) starts below 45% and stops above 60%;
   alert outside 35-65%, drain above 70%. The SGs of the loops in service take their water from the condenser:
   the pilot counts the water they still need and restarts the make-up earlier. **While you sleep in the game**,
   everything runs too fast to stop the make-up in time: once switched off, it can still pour half a condenser. So the
   pilot switches it off as soon as you fall asleep, and only starts it 30 s after you wake up. If you fell asleep while
   it was running, the level can go past 65%, up to 100%: the drain removes the excess as soon as you wake up (from 85
   to 62% in about 5 minutes at ×1 speed).
2. **Circulation** (cooling water): started as soon as a loop is in service, at **33% at least** like the game;
   above that, its speed follows the temperature (40 °C target).
   The pilot reads the **capacity of the pump** in the game, upgrades included. The piping lets only 60,000 L/min
   through, the flow of a class A pump at full speed: a stronger pump that runs faster wears and draws power without
   cooling any better. So, once the core is at power and the vacuum is made:

   | Pump | Flow at full speed (L/min) | Min speed in production | Max speed |
   |---|---|---|---|
   | Class A | 60,000 | 33% | 100% |
   | Class A, fully upgraded | 90,000 | 22% | 67% |
   | Class B | 90,000 | 22% | 67% |
   | Class B, fully upgraded | 135,000 | 15% | 45% |
   | Class C | 180,000 | 11% | 34% |
   | Class C, fully upgraded | 270,000 | 10% | 23% |

   The min speed keeps the flow of a class A at 33%; the pilot speeds up if the condenser heats up. The max speed is
   also the one used to cool the core at shutdown. A damaged pump runs slower than asked: the pilot asks it for more.
   The cooling and condensation upgrades need no setting: at this flow, the condenser is far from their limits.
3. **Vacuum**. In the game, the vacuum pump **draws its water from the retention tank** (2,000 L) and only
   makes vacuum by emptying it; only the ejectors fill it, with steam. That is what used to empty the retention
   tank ("low retention tank" alarm below 25%). So:
   - **no steam, no vacuum pump**: it stays off as long as the SGs have no steam;
   - as soon as an SG in service has steam, the **SMSI** (`STEAM_EJECTOR_STARTUP_MOTIVE_VALVE`, steam from the
     SGs) opens to 100% and fills the retention tank to **45%**;
   - **the SMSI takes its steam from the turbine bypass line** (read from the game's code, and it is what the
     game's own autopilot does: SGs held at 35-40 bar on the bypass during this filling, MSCV closed). With the
     bypass closed, nothing reaches the ejector ("motive steam 0") and the vacuum is never made: that was the
     failure of December 17 at 22:44, when the turbines in AUTO kept the bypass closed while waiting for a
     vacuum that could not be made. Now, as long as the SMSI is open, **the turbines in AUTO open the bypass**
     to at least 25% for a fully open SMSI (in proportion otherwise, "SMSI ejector: min bypass opening" setting), even
     without vacuum. With the turbines OFF, the condenser card tells you to open the bypass if the motive steam
     stays at 0;
   - the vacuum pump then starts in `STARTUP` down to **0.1 bar** (the game's operational vacuum), then
     switches to `OPERATIONAL`;
   - after that, the retention tank is held at **50%** by the motive steam, like the game's own controller:
     SMSI up to 50%, **OMSI** (`STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE`, steam from the turbines) from 15 to 30%
     (60% as long as the vacuum is not made). When the turbines are spinning, the OMSI goes first and the SMSI
     closes. The game only takes whole percentages: each valve keeps its notch as long as the request is within
     0.8% of it, with at least 5 s between two neighboring notches (a large difference goes through at once).
     Before, the OMSI flapped between 15 and 16% at every reading when the balance fell between the two;
   - the **return valve** (`STEAM_EJECTOR_CONDENSER_RETURN_VALVE`) stays closed: the game raises an alarm if it
     is open while the pump is running;
   - if the retention tank falls below 20% (no more steam), the vacuum pump is stopped and starts again at 45%.

| Phase | Condenser |
|---|---|
| Cold shutdown, no loop in service | The pilot touches nothing (you are preparing the plant). |
| Loop in service, no steam yet | Circulation at 33% whatever the pump, make-up; vacuum pump off, SMSI closed. |
| Steam in the SGs | SMSI at 100% (bypass opened for it) → retention tank at 45% → vacuum pump `STARTUP` → 0.1 bar → `OPERATIONAL`. |
| Power | Vacuum held, retention tank at 50%, by the OMSI first. If the vacuum is not made yet, the card says so ("vacuum NOT MADE YET"): the phase shown is that of the core. |

- **"Ready for steam"** = circulation pump running and vacuum established (0.1 bar; lost above 0.2 bar): shown
  on the card and under the "Condenser vacuum" dial. The condenser card does not touch the turbines or the
  bypass (the turbine card takes care of that), but it warns you (even when OFF) if steam is going to the
  condenser while it is not ready (to a turbine, or through the bypass without the SMSI using it to make the
  vacuum).
- **Manual valves** of the vacuum train: condenser suction (`VALVULA_VACIO_CONDENSADOR`), pump suction
  (`VALVULA_ENTRADA_BOMBA_VACIO`), vacuum breaker (`VALVULA_CON_VACIO_RELIEF`). The pilot checks their position
  and warns you; it never operates them.
- In TEST, nothing is sent. When switched OFF, the pilot closes the drain and the SMSI it had opened; the OMSI
  stays as it is (it holds the vacuum in production).
- The old saved settings for the vacuum (in % of vacuum), the minimum circulation and the retention tank are
  replaced once by these new values.

### Turbines and production

Inspired by how the turbines of a PWR are really run, adapted to the game. Each turbine goes through these
stages, shown on the card:

| Stage | What the pilot does |
|---|---|
| Stopped | MSCV closed (`MSCV_x_OPENING_ORDERED` at 0). The **bypass** (`STEAM_TURBINE_x_BYPASS_ORDERED`) sends the steam to the condenser to keep the SGs below 65 bar. |
| Run-up | Only **at power**, for the loops **in service**, with the condenser **ready** (circulation + vacuum at 0.1 bar) and the SG at 50 bar at least. A PID sets the MSCV (20% at most) to follow a ramp of 10 rpm per second up to 3,060 rpm, slowing down at the end so as not to overshoot. The **torque** (`STEAM_TURBINE_x_TORQUE`) sets limits on the MSCV: never closed below 4% torque (in the game, below ≈ 2% a turbine slows down abruptly), reopened if the torque goes below 3%, and no more than **15% torque** ("Max torque" setting of the run-up), because a generator that is off the grid already produces ≈ 400 MW × torque × speed / 3,060, which can only go into the **resistor banks**. This torque is also **limited by the capacity of the banks** (see below): with small banks, the turbine runs up more slowly but without exceeding them. The speed setpoint is never more than 100 rpm ahead of the turbine. The run-up takes about 5 to 6 minutes at ×1 with large banks, longer with small ones. |
| Ready to synchronize | The turbine is held at 3,060 rpm ± 10. The card tells you **"your turn: synchronize turbine n"**: bring the synchroscope needle to the top, then close its breaker. The pilot cannot do it: `GENERATOR_x_BREAKER` is read-only. If the turbine levels off lower (max speed = 3,060 + the synchroscope setting), the card asks you to adjust its speed at the synchroscope. If the city does not expect power yet, the card tells you to ask it for the start-up first. |
| On the grid | The pilot knows it from the **breaker** (`GENERATOR_x_BREAKER`: `True` = open), never from the kW: in the game, a spinning generator that is off the grid already shows some kW. The load rises in a ramp (0.5% of the generator per second, 2 MW/s for 400 MW) up to the **city demand + 2% + the plant's own consumption** (`POWER_FROM_TURBINE_KW` + `POWER_FROM_EXTERNAL_KW`, ≈ 0.3 MW), shared between the turbines on the grid, and never goes below **4% torque** (≈ 16 MW for a 400 MW generator): below ≈ 2%, the game makes the generator drop out. If demand is lower, or if the city expects nothing, the card says so; the excess goes to the resistor banks. The game's MSCV only moves **in 1% notches** (≈ 6.4 MW per notch at 73 bar in the reference game: 3% → 19.2 MW, 4% → 25.6 MW, 5% → 31.9 MW). Close to the setpoint, the pilot **picks the notch itself**: the closest to demand + margin among those that keep output **above demand plus the plant's own consumption** (20 MW requested → 4% = 25.6 MW, because 3% = 19.2 MW would leave the city short; the surplus goes to the resistor banks). It only changes notch once output is stable (8 s after the previous change), only goes down if the notch below stays 0.2 MW above demand, goes up one notch if output spends 2 s below demand, and for 10 minutes does not go back to a notch that fell below (no going back and forth). See the "To the notch" line on the card. Before December 18, output was held up to a third of a notch below the target: 19.2 MW for 20 MW requested. The MSCV stops opening if its SG goes below 45 bar. If the core briefly falls below its power temperature, the load is held (no extra load). |
| Load reduction | On "Shut down" (or during a power reduction), or if the condenser loses its vacuum (5 times faster): the load goes down to the minimum load (4% torque), then the card tells you **to open its breaker**. Once off the grid, the MSCV closes; during a shutdown, the last one keeps its speed to power the pumps. |

- **Bypass and vacuum**: as long as the SMSI is open, the bypass stays open at least in proportion to the SMSI
  (25% for an SMSI at 100%), **even without vacuum**, and holds the pressure: the SMSI takes its steam from that
  line, and without it the vacuum is never made (failure of December 17 at 22:44).
- **Bypass**: one PID per loop opens it when the SG pressure goes above 65 bar. It stays **closed if the
  condenser does not have its vacuum** (like the real-world ban on sending steam to a condenser without vacuum):
  the SG vents then take over on overpressure. During the core cooldown, it opens fully, even
  without vacuum, as long as the condenser circulation runs: no turbine receives steam any more. A
  message appears if it stays open above 20% with turbines on load: steam is going to the condenser instead of
  the turbines. **In the game, the bypass is served before the turbine** (the output of an SG is capped): wide
  open, it can take all the steam. So **as long as the turbine of its SG is spinning, the bypass stays at 90% at
  most**, and if the turbine lacks steam (torque below 4% with at least 10% MSCV, MSCV at its maximum, or, on
  load, output below its setpoint with at least 10% MSCV and no longer rising) for 2 s, the cap on its bypass
  comes down (5% at once then 5%/s below 3% torque, 1%/s between 3 and 4%) until it recovers; it goes back up
  gently when the turbine has margin again ("Steam to the turbines" line on the card). Turbine not started yet:
  only below 2% torque, for 6 s. If the SG goes 10 bar above the held pressure (75 bar), it is an **information
  message**: its output is at the cap, the core temperature is what sets its pressure (core at 350 °C: SG around
  75 bar), and reopening the bypass would not bring it down. Lower the core target temperature for lower SG
  pressures (or pick the "Eco" profile); the SG vent is still the relief. Before December 18, the SG came first: on December 17 at 23:53,
  the bypass went up to 100% and took all the steam of turbine 1 at 1,250 rpm, which fell back to 0 before
  starting again two minutes later.
- **Bypass and turbine on the grid**: in the game, the output of an SG is 0.5 × (bypass + MSCV), 50 at most (log
  of December 18 at 12:13). So the bypass gives a turbine on the grid the room for its MSCV **in advance**:
  bypass ≤ 98% − MSCV. When demand rises, the turbine takes the steam that the bypass was dumping into the
  condenser, and the output of the SG does not change: neither the SG pressure, nor its level, nor the core, nor
  the condenser move (tested on the mock game set up like the real one: 20 → 150 MW, SG between 69.1 and 69.8
  bar). Before, the bypass only gave way once the turbine was short of steam, and it also gave way during a
  simple load ramp (output lagging behind the setpoint), which made the SG rise.
- **Resistor banks**: a generator off the grid sends its current into the resistor banks (game code); whatever
  they do not absorb, above 1 MW, **wears the generator** ("low generator integrity" alarm). The "Off-grid
  current" line on the card shows these MW and the capacity reported by the game (`RES_ABSORPTION_CAPACITY_MW`).
  The run-up is **limited by that capacity**: a turbine off the grid produces no more than the "Resistor bank
  share" (80% by default, adjustable) of the capacity, shared between the spinning turbines that are off the
  grid. The pilot learns how many MW each % of torque and each % of valve gives: above the limit it closes, near
  it it stops opening, and halfway there it opens gently (1% every 10 s). The torque does not go below 4% (any
  lower and the turbine stops running up): if 80% of the banks do not cover that minimum (≈ 16 MW at
  synchronization), an alert asks you to add or repair banks. With small banks, **only one turbine starts at a
  time**: the next one waits until the first is on the grid. If the game reports **0 MW** (resistor bars not
  activated after a replacement, switches off), **no turbine is started**: the card says "Start on hold" and an
  alert asks you to connect them; a turbine that is already running is held at the floor. After a load loss, the
  turbine is caught with a torque suited to the banks.
- **Load loss** (breaker opened under load): the MSCV closes, the bypass opens at once to take the steam, and
  the turbine is caught at 3,060 rpm, ready to go back on the grid.
- **Overspeed**: a turbine off the grid above 3,150 rpm has its MSCV closed; above 3,300 rpm, the pilot sends
  **`STEAM_TURBINE_TRIP`** once (turbine trip, a last resort that can be unticked). The turbines then stay
  stopped until you press **"↺ Reset the turbines"** on the card, after checking.
- **Loop not in service**: its turbine is left to the player ("loop not in service"), as if its box were
  unticked.
- **Turbine left to the player**: untick its box under "Turbines in service"; the pilot no longer touches its MSCV or its
  bypass, and the other turbines make up the output.
- In TEST, nothing is sent. Fine settings (run-up, gains, bypass, overspeed) are in "Advanced settings". The old
  saved turbine settings (`gains`, `bypass_auto`, `min_opening`, `steam_pressure_low`, and since the evening of
  December 17 the speed gains `speed_gains`, replaced by `roll_gains`) are no longer read.

### Total demand (game event)

A game event (code read on December 18): from day 5, there is a 15% chance per day that it is scheduled ("Total
demand" window at the change of day); it starts the same day between 6:00 and 10:00 and lasts 1 to 3 days. During
that time the city takes **everything** the plant produces, every MW is paid for, and what goes beyond the
**installed power** (`POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW`, the sum of the generators of the installed
turbines) pays more: ×2 at 110%, ×4 at 120%, ×8 at 130%, ×16 at most. The game then stops sending the surplus to
the resistor banks (when diversion is automatic), and the city no longer penalizes the excess.

- **Setting** on the turbine card, "Total demand" line: **No** (output always follows demand), **Auto**
  (default: maximum output as long as the pilot sees the event in progress), **Forced** (maximum output right
  away, event detected or not; without the event, the surplus goes to the banks and an alert warns you).
- **Reading the save**: the API does not say whether the event is in progress ("MAXIMUM" is only written on the
  screen of the game), but the save holds its exact start and end. So the pilot reads the saves of the game on this
  PC (`AppData\LocalLow\Aerilian\Nucleares\Savegames`), and never changes them. The save of the current game is
  recognized by its game time, when the game is loaded or saved. The game schedules the event at midnight and
  autosaves right after, so the pilot can know about it before it starts. If the game still sends the surplus to the
  banks for 48 s, it was not the right save and the pilot goes back to demand.
- **Detection without a save** (pilot opened long after loading, game on another PC, autosave turned off): the pilot
  compares what the banks absorb
  (`RES_EFFECTIVELY_DERIVED_ENERGY_MW`) with what they should absorb without the event (on-grid output above
  demand + current of the generators off the grid). It takes at least 0.3 MW of surplus to decide, so output held
  at the notch above demand is enough. The game reports what the banks absorb 20 to 34 s late, so the pilot
  compares it with the lowest output and the highest demand of the last 40 seconds. Without this, a rise in
  demand was mistaken for the event and output surged (97 MW for a demand of 30, on December 27). The event is
  detected in about 45 s, its end in less than a minute (game seconds). Without a generator on the
  grid, without connected banks, or with diversion set by hand, the pilot cannot see it (the card says why); if
  it sees nothing for 60 s, it goes back to demand.
- **Pilot started, or game reloaded, in the middle of the event**: if the plant produces much more than the demand
  and the surplus does not go to the banks, the pilot holds the output during these 45 s instead of going back down
  to the demand. The overview shows the progress of the check.
- **During the event**: the target rises by **0.25% per second** of the generators on the grid (1 MW/s for a 400
  MW generator, adjustable) up to the **limit** (100% of the installed power by default, from 10 to 150%), never
  beyond the capacity of the transformers read in the game (alert threshold included). Each generator goes at most to
  the limit in % of torque, never less than 100% (above 100% torque, the game wears it faster):
  production stays on the last admission step under these limits. The torque shown is not enough to know the
  turbine's maximum: with its compensator, the game keeps it frozen while the admission moves only a little,
  although the MW follow. The pilot only measures it when the torque has just reached its value (before
  December 30, production kept going back and forth between 329 and 348 MW). The rise is
  **paused** if the core goes 8 °C below its target or within 10 °C of the alarm (390 °C), if an SG approaches the
  "MSCV blocked" threshold or lacks water, or if the condenser vacuum gets worse; the target **comes back down**
  if the core reaches the alarm or goes 16 °C below its target, if an SG goes below that threshold, or if the
  condenser loses its vacuum. Safety does not change (automatic SCRAM at 420 °C).
- **If the game lights its "overloaded transformers" alarm** anyway (a lever down or a transformer under
  construction does not show in the API), output comes down at once below what set it off, and stays there until
  the capacity goes up or the event ends. An alert tells you.
- **On the overview**, the Production card shows "Demand MAX" and the maximum targeted, with what sets it
  (turbines or transformers), instead of the deviation from the usual demand.
- **End**: back to the usual target at 2% per second of the generators on the grid (8 MW/s for 400 MW); the
  surplus on the way down goes to the banks.
- The card shows the target, the output delivered in % of the installed power, and the game's bonus at that level.
  With a single loop in service, output levels off around 345 MW (one generator) for 1,200 MW installed: the
  bonuses above 110% are out of reach.

### Transformer and resistor banks

From the game's code: the current of the generators on the grid goes through the transformers to the grid;
whatever exceeds demand (diversion threshold) and **all the current of the generators off the grid** go into the
connected resistor banks. Without a connected bank, that current wears the generators.

- **Maximum capacity**: the sum of the banks built, read in the inventory of the game (class A = 90, B = 120, C =
  250, +10% per upgrade). If the game does not give it: number of banks × capacity of one bank, measured (reported
  capacity ÷ connected banks); as long as no bank is connected, the
  "Capacity of one bank (fallback)" setting is used (250 MW). **Current capacity**: what the game reports for the
  connected banks (`RES_ABSORPTION_CAPACITY_MW`), 0 MW if the resistor bars are missing or burnt out. **Absorbed
  now**: `RES_EFFECTIVELY_DERIVED_ENERGY_MW`, in MW and in % of the current capacity. Gauges on the "Substation"
  card.
- **Each bank** (read from `RESISTOR_BANKS_JSON` every second, separately from the rest): connected,
  disconnected, destroyed or missing, its temperature and its switch. Right after a re-arm, the capacity follows
  at once but the state of the banks lags by a second or two: the card then shows "re-armed, state to be read
  again shortly" and "reading the state of the banks again", and only concludes "no effect" once the state has
  been read.
- **The game's trap**: the switch of a bank only connects it at the moment it is operated. A bank that was built,
  repaired or refitted while its switch was already on stays disconnected (0 MW although everything is on). In
  AUTO, the pilot switches it off then on again after 10 s (2 attempts, one minute apart); after that an alert
  asks you to look in the game (bars, maintenance, the bank's diversion lever). When OFF, an alert tells you to do
  it by hand. A destroyed bank is left alone. Going back to OFF during a re-arm puts the switch back on.
- **Transformers**: one line for each (capacity, upgrades included, and integrity). A destroyed transformer, or one
  under maintenance, does not count. The game shares the power between them in proportion to their capacity (A =
  150, B = 250, C = 350, +10% per upgrade, reduced by wear), so what matters is the total. Their load is
  **estimated**: on-grid output minus the surplus sent to the banks. The game damages them above 120%: alert above
  100% for 30 s (adjustable). If the game does not give its inventory, the fallback settings are used (1 × 150 MW,
  the transformer a new game starts with). Their lever does not show in the API.
- Alerts: banks loaded above 90% for 20 s (they wear out and burn their bars around 90-100%), main switch off
  while a turbine is spinning, banks connected but 0 MW.
- The **generator breakers** and the **transformer levers** cannot be controlled through the API: they are left to
  the player.

### Core thresholds ("Advanced settings" on the core card)

Target 350 °C (green zone of the dial: 300-400 °C), **alarm 390 °C** (red dial, emergency boration if boron is in
AUTO), **safety insertion 400 °C**, **automatic SCRAM 420 °C**. These are the game's own alarm steps: best kept. The old saved thresholds (420 / 450 / 550 °C), the
old rod floor (94% insertion) and the old 5% steps are no longer read: the new values apply.

## Upgraded components

In the game, upgrading a component changes its effect: a fully upgraded pump gives much more flow at the same
speed, an upgraded turbine more MW for the same opening… The pilot's settings were made for a certain effect: if it
doubles, the control reacts twice too strongly and starts to oscillate. The game's API does not give the upgrade
levels, except for the **pump capacity** (`COOLANT_SEC_CIRCULATION_PUMP_x_CAPACITY` and
`COOLANT_CORE_CIRCULATION_PUMP_x_CAPACITY`, and `VALVE_PANEL_JSON` for the condenser one). So the pilot **measures for itself**, while running, what each actuator
delivers, and compares it with a **reference** effect: the first reliable measurement (one minute of measuring),
saved in `data/composants.json`. From that it gets a **factor** (×2 = a component twice as strong, limited to
between ×0.2 and ×5):

| Component | What the pilot measures | What it adapts |
|---|---|---|
| Secondary pumps (SG) | water into the SG per % of speed, and the capacity reported by the game | gains of the level PID divided by the factor, feedforward using the measured flow, finer command step |
| Turbines | MW per % of MSCV and per bar of steam, once on the grid | gains of the power and speed PIDs divided by the factor, finer command step |
| Primary pumps | capacity reported by the game | speed of the pumps (see "Automatic speed of the primary pumps"); option to keep the original flow |
| Boron dosing | ppm gained per g/min injected, on each injection | injection pulses shortened accordingly |
| Boron filtration | share of the boron removed per % of filter, on each dilution | dilution pulses shortened accordingly |
| Condenser circulation | capacity reported by the game, compared with a class A pump | speed of the pump (see "Condenser") and gains of the temperature PID divided by the factor |
| Rods | effect learned by the core model | requested heat translated into rod position |

When the capacity of a pump changes, the pilot adapts **right away**, without waiting for the measurement, then
refines it, and announces it in the alerts (in blue). A factor that changes by more than 15% is also announced.

On the Settings page, the **"Upgraded components"** card shows, for each component, its factor, where it comes from
(measured, game capacity, by hand…) and what it adapts. Below it, **"Component settings (fallback)"** lets you
choose, for each group, "measured" (recommended), "by hand" (you give the factor, if the measurement is wrong in
your game) or "ignored" (original settings). The **"Use the current state as the reference"** button is for after
you have tuned gains by hand for your current components: all the factors start again from ×1, except the condenser
circulation one, always compared with a class A pump.

On the mock game, turbines that are twice as effective make the MSCV valves flap constantly without compensation
(4,800% of cumulative movement in 40 minutes); with it, they move as they do with the original turbines (less than
100%) and output follows demand.

## Logs on disk

Each time it starts, the pilot writes to `data/journaux/` (**"Open the log folder"** button on the Settings page,
"Full log" card):

- **`journal_<date>_<time>.jsonl.gz`**: the **full log** of the session, one file per start of the pilot (for example
  `journal_2026-12-17_15h32m10.jsonl.gz`). It contains:
  - **every variable read from the game** (all 320), and the valve panel when it changes;
  - **the state of the pilot**: mode of each system (OFF / TEST / AUTO), state and lines of each card (phase, stage,
    core program, effective setpoints…), each **PID** (setpoint, reading, P, I and D terms, output and gains), the
    **factors of the upgraded components**, the pilot's **alerts**, the game's alarms, and the health of the link
    (readings per second, response time);
  - **to the instant**: each **command** (sent, TEST or refused, with the game's response time), each **change of
    setting or mode** and each button (start, shut down, reset…), each change of **phase**, the **pauses** and the
    link **dropouts**.
- `coeur.csv`: one line per second with the game time, the game speed, the phase, the core program, the temperature,
  the heating rate, the setpoint, the rods (position and order), the boron, the safety state, the modes and the
  alerts;
- `commandes.csv`: every command from the pilot, marked as sent, TEST or refused.

With the mock game (`essai_faux_jeu.bat`), everything goes to `data/essai/journaux/`, separately.

The two spreadsheets (5 sessions kept: `coeur-1.csv`, `coeur-2.csv`…) open directly in Excel or LibreOffice. The full
log is meant for analysis (one JSON line per record, compressed; its format is described at the top of each file).

### Full log settings ("Full log" card)

- **One line every 0.5 s of game time** by default (choices: every reading, 0.2 s, 0.5 s, 1 s, 2 s or 5 s of game
  time). Nothing is written while paused. During a **critical alert**, one line per reading (checkbox), to see an
  incident in detail.
- **Size under control**: each line only keeps the values that have changed (with a complete state every minute), all
  of it compressed. Measured on the mock game: about 5 MB per game hour at 0.5 s; the real game has more variables, so
  expect 5 to 15 MB. Above **25 MB**, the log continues in `…_suite2.jsonl.gz`, `…_suite3`…; above **2,000 MB** for all
  the full logs together, the oldest are deleted (both settings can be changed).
- **No slowdown of the readings**: the reading thread only copies the values (less than 0.02 ms per reading, measured)
  and passes them to a "log" thread that compresses and writes. If the disk cannot keep up, lines are lost and
  counted; the readings never wait. The spreadsheets go through this thread too.
- The file is written in blocks every 10 s: if the pilot is closed abruptly, you lose the last 10 seconds at most.
- "Save the full log" checkbox: unticked, nothing more is written (the spreadsheets continue); ticked again, a new
  `_suite` file begins.

### Sending a log to report a problem

1. Click **"Open the log folder"** (Settings page, "Full log" card).
2. Take the file `journal_<date>_<time>.jsonl.gz` of the session in question (the date and time are those when the
   pilot was started), and its `_suite2`, `_suite3`… if there are any.
3. Attach it to an issue on the GitHub repository, saying roughly when the problem happened (PC time or game time). No
   need to extract it.

After an incident on the core, `coeur.csv` is useful too (it is replaced at the next start; the previous 5 are kept as
`coeur-1.csv`…).

## Things to check in the real game

- The pilot assumes that 100% = rods inserted (game manual). This can be changed under "Command format and rod
  direction", on the Settings page.
- Booleans are sent as `True` / `False` and decimals with a point: if the game refuses a command, the log says so and
  the format can be changed in the same place.
- Boron filtration needs two things done **by hand**: the boron filter pump switched on (in the control room or in the
  chemistry room), and the inlet and outlet valves of the ion column open (chemistry room). The pilot only sets the
  speed of the pump, and leaves it at 0% when there is nothing to filter: you can leave the switch on. It tells you what
  is missing: a pump that does not start, or a closed valve. While the pump does not start, it asks for 1% so as to see
  it run as soon as you switch it on.
- Boron injection needs nothing done by hand: the dosing pump has no switch, the requested dose turns it on. The game
  takes up to about 2 s of real time to power it, at any game speed: an injection only counts down once the pump runs.
  The pilot warns you if the pump does not start within 5 s of real time (6 s at ×1).
- The PID gains were only tuned on the mock game: start with one system at a time, watching the curve in the game.
- Core: first do a start-up with the core in TEST (the log shows the positions the pilot would send), then in AUTO,
  with boron and safety in AUTO as well (boron is what slows things down if the rods reach their lowest). Watch the
  heating rate and the "The core ignites at" line on the card: if the rate oscillates, lower the "Strength of the
  correction (Kp)" of the "Heating rate correction (PID)"; if the rods still move too often, raise the "Smallest rod
  movement" (advanced settings). The gains were only tuned on the mock game,
  which imitates the game's core from its code and a session log.
- SGs: put them in TEST first and compare in the log what the pilot would send. To be confirmed:
  `STEAM_GEN_x_VENT_SWITCH` at `True` does mean "vent open" (it is so in cold shutdown in the reference game);
  `STEAM_GEN_x_OUTLET` and `_INLET` use the same units (otherwise the "feedforward" line of the card will be wrong:
  untick it in the advanced settings); the SGs are empty in cold shutdown, and filling them at 25% pump speed takes time
  and empties the condenser, whose make-up must be running.
- Boron: the injection rate (`CHEM_BORON_DOSAGE_ORDERED_RATE`) and the filter speed have not been seen in action in the
  game yet. Put boron in TEST first during a preboration and a start-up, then in AUTO. The pilot warns you if the dosing
  or filtration pump stays off. The boron card also shows `CORE_STATE_CRITICALITY` and `CORE_FACTOR` (−5 and 0 in
  shutdown) to learn what they mean during start-up.
- Loops: switch on the primary pump and the secondary pump of the loop you are using yourself (the API cannot). The
  "Loops in service" line of the SG card must show that loop alone; the others "not in service".
- Condenser: the retention tank should no longer empty when cold. To be confirmed: the vacuum pump only starts when the
  retention tank reaches 45% with steam in the SG; the condenser pressure (`CONDENSER_PRESSURE`) does come down to 0.1
  bar when the vacuum is made; the vacuum pump accepts `START` (otherwise tick "True / False command" in its advanced
  settings); the `STEAM_EJECTOR_*` valves are indeed the ones shown on the valve panel (`VALVULA_ENTRADA_EJECTOR_EVA` /
  `_TUR`, `VALVULA_RETORNO_CONDENSADOR`): if the pilot warns that one of these valves "stays closed", open it by hand;
  the capacity of the retention tank (2,000 in the reference game, 40,000 in NuCon); how long the vacuum takes to be made
  in the game.
- Turbines: put them in TEST first during a start-up. To be confirmed: `MSCV_x_OPENING_ORDERED` and
  `STEAM_TURBINE_x_BYPASS_ORDERED` do go from 0 to 100% (the reference game in shutdown shows both at 100%: the pilot
  will close them); the 50 bar starting pressure and the bypass setpoint (65 bar) suit your game (if the bypass stays
  open in production, raise its setpoint); while you are adjusting the synchroscope, if its buttons and the pilot get in
  each other's way, turn the turbines OFF while you synchronize, then back to AUTO (the pilot picks up the on-grid
  turbine smoothly); `STEAM_TURBINE_TRIP` has never been tried: we do not know whether it resets by itself in the game.
  The manual turbine valves (`VALVULA_ENTRADA_TURBINA_*`, open in the reference game) are not touched.
- Upgraded components: look at the "Upgraded components" card after a first rise to power. To be confirmed: the pump
  capacity (`..._CAPACITY`, 90 for the SG pumps and 3,000 for the primary pumps in the reference game) does change when
  you upgrade them; the factors stay close to ×1 as long as you upgrade nothing (otherwise, set the group concerned "by
  hand" to 1 or to "ignored", and report it); measuring boron needs injections or dilutions long enough for the
  concentration to move by at least a few tenths of a ppm.

- Maintenance mode: never tried in the real game. Work on a copy of your save the first time. To be confirmed:
  `CORE_OPERATION_MODE` does accept `SHUTDOWN` then `NOMINAL`; the `VALVULA_ENTRE_BC_Y_EVA_*` and
  `VALVULA_SALIDA_NUCLEO_*` valves close and open again; a primary pump brought down to 0% restarts when it is given a
  speed again (otherwise the pilot asks you to turn its switch back on); `CORE_BAY_x_FUEL_LOADING` raises and lowers the
  fuel; the component table says "ready" when the in-game tablet accepts the repair.

## Console mode

```powershell
cargo run --release -- --dump
```

Queries the game once, prints all the variables in the console and saves the files in `data/`. Other options:
`--port 8785`, `--url http://localhost:8785`, `--interval-ms 100`, `--data-dir data`, `--help`.

The optimized pilot (`--release`) has no console of its own: these modes write to the one that started them (PowerShell,
command prompt, `cargo run`, .bat file).

```powershell
cargo run --release -- --mesure
```

(or double-click `mesure_liaison.bat`). Measures the link with the game, read-only (no commands): response time of
`WEBSERVER_BATCH_GET`, connection kept open or not, two readings at once, valve panel, and for 10 s how often the game
changes its values. The report is written to `data/mesure_liaison.txt`.

## Reading speed and game speed

- The pilot reads the whole game **10 times per second** at ×1 speed (`--interval-ms`, 100 ms by default), over a
  connection that is kept open. At ×2 or ×3, it reads 2 or 3 times more often (never faster than every 40 ms): it sees
  the game at the same rate in game time.
- Commands go out in their own queue, without delaying the next reading; a command that has not left yet is replaced by a
  newer one for the same variable, and those from safety go first. The valve panel (a large response) is read separately
  every 5 s, and the state of the resistor banks (a small response) every second.
- All the automatic systems count in **game time** (real time × `GAME_SIM_SPEED`): at ×3, a ramp, a 60 s wait or a
  heating rate are worth the same in game time as at ×1.
- Game paused (`GAME_SIM_SPEED` = 0): everything is frozen from the first reading (integrals, ramps, timers), and the
  pilot only reads twice per second.
- At the top of the window: readings per second, the game's response time, the age of the values shown, how long the
  pilot takes to calculate, and the commands waiting. The "Game" box, at the top of the window, shows ×1, ×2, ×3 or
  "paused".

## Compiling the pilot yourself

Only needed to change the code, or to use the mock game.

1. Install **Rust** from [rustup.rs](https://rustup.rs). If it offers to install the Visual Studio C++ tools, accept:
   they are needed to compile.
2. Download the repository: green **Code** button, then **Download ZIP**, and extract it (or use `git clone`).
3. Double-click `lancer.bat`: it compiles the pilot if needed, opens the dashboard, then closes by itself (if there is a
   compilation error, it stays open to show it). The first run takes several minutes. Or, in a terminal opened in this
   folder:

```powershell
cargo run --release
```

## Tests

```powershell
cargo test --release
```

330 tests (328 in the library, 2 for robustness). Many are closed-loop runs in which the pilot operates the mock game:

- **Core and boron**: complete start-up from cold shutdown and shutdown on order, full shutdown down to a cold core (off
  the grid, rods, pumps at full speed), with one or three loops, with or without the external supply, cancelled, sped up or resumed after an
  update, shutdown finished by boron with worn rods, no restart after a SCRAM, preboration,
  reboration and dilution, runaway core, start-up without hunting or power spikes at 700 and 2,000 ppm then holding
  350 °C, core model learned then reused, start-up without `CORE_FACTOR`, start-up with 2, 3, 7 and 9 cells and one hour of
  production with 3 and 9, cell added at full power, cell without rods, rod bank not switched on, steady rods without boron, emergency boration
  above the alarm, automatic SCRAM at 420 °C.
- **SGs, pressurizer and condenser**: a full start-up → power → shutdown procedure, three-element control, overpressure
  with the vent, overfilling with the drain, start-up with a single loop in service (loops 2 and 3 never commanded),
  secondary pump off reported and waited for, retention tank not emptied when cold then held at 50% without flapping,
  manual valves checked, SG pumps really at 0 in shutdown.
- **Turbines and production**: run-up without going over 3,060 rpm, waiting for the vacuum, turbine off the grid that
  shows kW without being taken for on-grid, steam kept from the bypass, minimum load of 4% torque, output at the tightest
  notch above demand (20, 25, 18, 30 then 20 MW), sharp rise in demand (20 → 150 MW) without the SG moving, run-up limited
  by small resistor banks, one turbine at a time, no start with banks at 0 MW, load loss and going back on the grid,
  overspeed with trip and reset, turbine left to the player.
- **Total demand**: detected then pushed to the maximum, back to demand at the end, no false alarm before, limits
  respected, forced mode, a single 150 MW transformer never overloaded, different upgraded transformers and one added
  during the event, output lowered when the game says they are overloaded, game without an inventory.
- **Resistor banks and transformers**: re-armed in AUTO but not when OFF or in TEST, main switch restored, destroyed bank
  left alone, bank in maintenance given up after two attempts, overloaded banks, estimated transformer load.
- **Upgraded components**: ×2 turbines without flapping, ×3 SG pumps taken into account as soon as their capacity changes,
  ×2 boron pump, original primary flow kept as an option, settings by hand, ignored and new reference.
- **Maintenance mode**: whole plant from full power to the state required for repairs then back into service, nothing
  stopped before the core is cold, what is stopped kept stopped, one loop taken out while the others produce, last turbine
  never taken out, circuits emptied safely, valves closed at 0, then water put back before the pumps, other options, system on OFF left to
  the player, resumed after an update or after the program was closed.
- **Component condition**: colors and advice at the limits of the game, report read in the seven languages of the game and
  in any order, age of the report, time left, wear of the control rods.
- **Program**: TEST mode sends nothing, smooth change from TEST to AUTO, PID that reaches its limit, same behavior at ×1
  and ×3, everything frozen while paused, full reading loop, log read back identically, limited disk space and slow disk,
  screen areas without overlap from 520 to 2,600 px wide, missing or absurd values shown without crashing, readable text on
  every background, every text of the code translated into English, settings that fit in their card in every language,
  update offered only when the content of the code has changed or a newer version is published, hourly
  check that survives a restart, damaged download refused.

The size of the log over one hour of the mock game is measured separately:

```powershell
cargo test --release -- --ignored --nocapture taille_du_journal
```

## How the code is organized

```
installer/             the setup: Inno Setup script (nucleares-pilot.iss), icon and pictures (drawn by images.py)
src/
  main.rs              entry point (window without a console, --dump or --mesure mode, data/erreurs.txt)
  update/              one-click update: versions published on GitHub, fingerprint of the sources (also used by
                       build.rs), compilation by cargo, handover between the old program and the new one
  lib.rs               modules shared by the pilot and the mock game
  config.rs            game address, reading rate, command-line options
  lang/                languages of the screen: one <code>.json file per language, tr! and text! macros
  pid.rs               generic PID controller (anti-windup, bumpless transfer)
  telemetry/           reading the game, sending commands, reading the valves and the log (journal.rs, logbook.rs), each in its own thread
  control/
    mod.rs             the pilot: one control cycle per reading of the game
    settings.rs        OFF / TEST / AUTO modes, setpoints and settings
    plant.rs           typed view of the plant built from the game's variables
    phase.rs           operating phase (shutdown, start-up, power, reduction)
    city.rs            does the city expect power? If not, its demand counts as 0
    capacity.rs        plant capacity worked out from the game (generators, transformers, loops, banks)
    inventory.rs       capacity of each transformer, bank and generator, read in the inventory of the game
    savegame.rs        "Total demand" event, rod wear, date of the report and bank diversion, read in the save of the game
    outbox.rs          commands to send (without flooding the game, with read-back)
    safety.rs          anti-SCRAM safety
    reactor.rs         core (start-up, production, shutdown) and boron (by phase)
    core_model.rs      learned core model (ignition, slope, chemistry), data/modele_coeur.json
    quench.rs          core that stays lit with the rods fully in: boron finishes the shutdown
    cells.rs           fuel cells and their rod banks: heat of the whole core, banks that follow
    xenon.rs           xenon forecast (equilibrium, delay, enough rods or boron to filter), best boron level
    lowest_heat.rs     lowest heat that holds the core temperature
    core_target.rs     target core temperature: yours, or adapted to the steam needed
    primary.rs         primary pumps and pressurizer
    pump_speed.rs      automatic speed of the primary pumps
    secondary.rs       steam generators (by phase, three-element control, vents)
    turbine.rs         turbines and production (start, synchronization, load, reduction, overspeed)
    circulation.rs     useful speeds of the condenser circulation pump
    condenser.rs       condenser (by phase: make-up, circulation, vacuum, ejectors, retention tank)
    handover.rs        handover to the pilot restarted by an update (modes, core order)
    grid.rs            transformer and resistor banks (re-arming, capacity, estimated load)
    maintenance.rs     maintenance mode: ordered shutdown, holding, return to service
    wear.rs            component wear, read from the game's maintenance report
    condition.rs       component condition: limits, advice, time left
    components.rs      upgraded components: measuring the real effect, factors, data/composants.json
  sim/                 mock game (simplified model + HTTP server) and closed-loop tests
  bin/faux_jeu.rs      the mock game program
  ui/                  window
    app.rs             menu, top banner, Settings page, Variables page
    overview.rs        overview: production, dials, alerts, system cards
    element_view.rs    system page: alerts, readings, settings
    cells_view.rs      map of the 9 fuel cells, on the core page
    maintenance_view.rs  Maintenance page: buttons, steps, component condition, options
    pilot_view.rs      setpoints, advanced settings, tools, Commands page
    trend.rs           output curve over the last 10 minutes
    widgets.rs         building blocks: card, dial, gauge, OFF / TEST / AUTO switch
    theme.rs, icons.rs, fonts/   colors, icons, embedded fonts and their licenses
    steady.rs          heights kept for 10 s: the screen does not jump
    update_view.rs     "Update" banner, "Updates" card of the settings
    close_view.rs      question before closing a pilot that is running the plant
```

### Texts and languages

The texts are written in French in the code, where they are used, with two macros that work like `format!`:
`tr!("…")` for the screen, and `text!("…")` for what goes both to the screen and to the logs, which stay in French.

- **Changing or adding a text**: add its translation to `src/lang/en.json` (`"French text": "translation"`). The tests
  list the texts that are missing. In the other languages, a missing text is shown in English.
- **Placeholders** (`{}`, `{level:.0}`) are copied as they are into the translation. To change their order, give the
  unnamed ones their number: `{0}`, `{1:.0}`.
- **Adding a language**: its `.json` file, one line in each list of `src/lang/mod.rs`, and its Windows font in
  `src/ui/theme.rs` if it does not use the Latin alphabet. Languages written from right to left are not supported by
  the window library (`egui`).
