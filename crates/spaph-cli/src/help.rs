//! Help text for the console/OSC commands.

/// Collect one output line into the help output buffer.
macro_rules! push_line {
    ($out:expr, $($arg:tt)*) => {{
        $out.push(format!($($arg)*));
    }};
}

pub(crate) fn print_help_all() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - Simple Portable Audio Plugins Host");
    push_line!(out, "Commands:");
    push_line!(out, "  help                          Show this help");
    push_line!(out, 
        "  plugin load <path>[,<class>] [as <name>] [auto]  Load a plugin; optional class, alias, auto-connect"
    );
    push_line!(out, "  plugin fav add <name-or-path>   Add a plugin to favorites");
    push_line!(out, "  plugin fav remove <name-or-path> Remove a plugin from favorites");
    push_line!(out, "  plugin scan                    Scan plugin_dirs and build plugin-index.json");
    push_line!(out, "  plugin classes <path>          List the plugin classes contained in a VST3 bundle");
    push_line!(out, "  plugin list                   List loaded plugins");
    push_line!(out, "  plugin list avail [pattern]    List available plugins from the index");
    push_line!(out, "  plugin list fav [pattern]      List favorite plugins");
    push_line!(out, 
        "  plugin unload <id|all>        Unload a plugin by id or alias, or all plugins (also disconnects MIDI and audio)"
    );
    push_line!(out, 
        "  plugin show <id>              Open plugin editor window (VST2 and VST3); prompt stays usable"
    );
    push_line!(out, "  plugin hide <id>              Close plugin editor window");
    push_line!(out, 
        "  plugin connect <src> <dst>    Feed plugin <src>'s output into plugin <dst>'s audio input"
    );
    push_line!(out, "  plugin disconnect <dst>       Remove the audio input link of plugin <dst>");
    push_line!(out, "  plugin preset list <id>       List presets of a plugin");
    push_line!(out, "  plugin preset select <id> <n> Select a preset (1-based)");
    push_line!(out, "  plugin preset scan <dir>      Scan a directory for preset files");
    push_line!(out, "  plugin preset load <id> <file> Load a preset file into a plugin");
    push_line!(out, "  plugin preset save <id> <file> Save current state as preset file");
    push_line!(out, "  plugin param list <id>         List plugin parameters");
    push_line!(out, "  plugin param get <id> <idx>   Get a parameter value");
    push_line!(out, "  plugin param set <id> <idx> <value>  Set a parameter value");
    push_line!(out, "  plugin gain <id> <level>      Set host-side output gain for a plugin");
    push_line!(out, "  midi list                     List virtual devices and MIDI input ports");
    push_line!(out, "  midi listen <virtual> [ch]    Capture MIDI input, optional channel filter 1..=16");
    push_line!(out, 
        "  midi connect <virtual> <id> [only <range>] [ch] [NOCC|CC|ALL] [transpose <offset>]  Connect MIDI"
    );
    push_line!(out, "  midi device                   Show virtual MIDI devices (midi1..midiN) and bindings");
    push_line!(out, "  midi device <virtual> <name|index>  Bind virtual device to a real MIDI input (rest of line)");
    push_line!(out, "  midi device <virtual>         Disconnect virtual device from its real input");
    push_line!(out, "  midi disconnect               Stop all MIDI connections");
    push_line!(out, "  midi stats [reset]            Show or reset MIDI event counters");
    push_line!(out, "  midi transpose [<offset>]     Set or show global MIDI transpose in semitones");
    push_line!(out, "  midi disconnect <virtual> <id> [ch]  Disconnect one MIDI connection");
    push_line!(out, "  audio list                    List audio output devices");
    push_line!(out, "  backend list                  List available audio backends");
    push_line!(out, "  audio connect <id>            Connect plugin output to the current audio device");
    push_line!(out, 
        "  audio device <name|index>     Set the current audio output device (restarts stream)"
    );
    push_line!(out, "  audio disconnect [id]         Disconnect audio (one or all)");
    push_line!(out, "  audio master <level>          Set master output gain");
    push_line!(out, "  backing                      Show backing track status");
    push_line!(out, "  backing load <name>           Load a backing track (name may contain spaces)");
    push_line!(out, "  backing unload                Unload the backing track");
    push_line!(out, "  backing play                  Start playback");
    push_line!(out, "  backing pause                 Pause playback");
    push_line!(out, "  backing stop                  Stop playback");
    push_line!(out, "  backing begin                 Seek to the beginning");
    push_line!(out, "  backing seek <seconds>        Seek by a relative number of seconds");
    push_line!(out, "  backing gain <level>          Set backing track volume (absolute dB)");
    push_line!(out, "  disconnect all                Stop all audio and MIDI connections");
    push_line!(out, "  disconnect audio              Stop all audio connections");
    push_line!(out, "  disconnect midi               Stop all MIDI connections");
    push_line!(out, 
        "  exec <script> [name=value...] Run a script file (relative to the config file folder), passing its parameters"
    );
    push_line!(out, 
        "  session save <name>           Save current session (directory, or .zip if name ends in .zip)"
    );
    push_line!(out, "  session overwrite <name>      Replace an existing saved session (force)");
    push_line!(out, "  session load <name>           Load a saved session (directory or .zip)");
    push_line!(out, "  quit | exit                   Exit the shell");
    out
}


pub(crate) fn print_help() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - Simple Portable Audio Plugins Host");
    push_line!(out, "Commands:");
    push_line!(out, "  help [topic|all]              Show this help, a topic, or all commands");
    push_line!(out, "  quit | exit                   Exit the shell");
    push_line!(out, "  disconnect all|audio|midi     Tear down connections");
    push_line!(out, "  backend list                  List audio backends");
    push_line!(out, "  exec <script> [name=value...]  Run a script");
    push_line!(out, "  session save|overwrite|load   Save, replace, or load a session");
    push_line!(out, "");
    push_line!(out, "Topics: plugin, midi, audio, backing, session, disconnect, exec, all");
    push_line!(out, "Use 'help <topic>' for details, or 'help all' for the full list.");
    out
}

pub(crate) fn print_help_plugin() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - plugin commands:");
    push_line!(out, 
        "  plugin load <path>[,<class>] [as <name>] [auto]  Load a plugin; optional class, alias, auto-connect"
    );
    push_line!(out, "  plugin fav add <name-or-path>   Add a plugin to favorites");
    push_line!(out, "  plugin fav remove <name-or-path> Remove a plugin from favorites");
    push_line!(out, "  plugin scan                    Scan plugin_dirs and build plugin-index.json");
    push_line!(out, "  plugin classes <path>          List the plugin classes contained in a VST3 bundle");
    push_line!(out, "  plugin list                   List loaded plugins");
    push_line!(out, "  plugin list avail [pattern]    List available plugins from the index");
    push_line!(out, "  plugin list fav [pattern]      List favorite plugins");
    push_line!(out, 
        "  plugin unload <id|all>        Unload a plugin by id or alias, or all plugins (also disconnects MIDI and audio)"
    );
    push_line!(out, 
        "  plugin show <id>              Open plugin editor window (VST2 and VST3); prompt stays usable"
    );
    push_line!(out, "  plugin hide <id>              Close plugin editor window");
    push_line!(out, 
        "  plugin connect <src> <dst>    Feed plugin <src>'s output into plugin <dst>'s audio input"
    );
    push_line!(out, "  plugin disconnect <dst>       Remove the audio input link of plugin <dst>");
    push_line!(out, "  plugin preset list <id>       List presets of a plugin");
    push_line!(out, "  plugin preset select <id> <n> Select a preset (1-based)");
    push_line!(out, "  plugin preset scan <dir>      Scan a directory for preset files");
    push_line!(out, "  plugin preset load <id> <file> Load a preset file into a plugin");
    push_line!(out, "  plugin preset save <id> <file> Save current state as a preset file");
    push_line!(out, "  plugin param list <id>         List plugin parameters");
    push_line!(out, "  plugin param get <id> <idx>   Get a parameter value");
    push_line!(out, "  plugin param set <id> <idx> <value>  Set a parameter value");
    push_line!(out, "  plugin gain <id> <level>      Set host-side output gain for a plugin");
    out
}

pub(crate) fn print_help_midi() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - midi commands:");
    push_line!(out, "  midi list                     List virtual devices and MIDI input ports");
    push_line!(out, "  midi listen <virtual> [ch]    Capture MIDI input, optional channel filter 1..=16");
    push_line!(out, 
        "  midi connect <virtual> <id> [only <range>] [ch] [NOCC|CC|ALL] [transpose <offset>]  Connect MIDI"
    );
    push_line!(out, "  midi device                   Show virtual MIDI devices (midi1..midiN) and bindings");
    push_line!(out, "  midi device <virtual> <name|index>  Bind virtual device to a real MIDI input (rest of line)");
    push_line!(out, "  midi device <virtual>         Disconnect virtual device from its real input");
    push_line!(out, "  midi disconnect               Stop all MIDI connections");
    push_line!(out, "  midi stats [reset]            Show or reset MIDI event counters");
    push_line!(out, "  midi transpose [<offset>]     Set or show global MIDI transpose in semitones");
    push_line!(out, "  midi disconnect <virtual> <id> [ch]  Disconnect one MIDI connection");
    out
}

pub(crate) fn print_help_audio() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - audio commands:");
    push_line!(out, "  audio list                    List audio output devices");
    push_line!(out, "  backend list                  List available audio backends");
    push_line!(out, "  audio connect <id>            Connect plugin output to the current audio device");
    push_line!(out, 
        "  audio device <name|index>     Set the current audio output device (restarts stream)"
    );
    push_line!(out, "  audio disconnect [id]         Disconnect audio (one or all)");
    push_line!(out, "  audio master <level>          Set master output gain");
    out
}

pub(crate) fn print_help_backing() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - backing commands:");
    push_line!(out, "  backing                      Show backing track status");
    push_line!(out, "  backing load <name>           Load a backing track (name may contain spaces)");
    push_line!(out, "  backing unload                Unload the backing track");
    push_line!(out, "  backing play                  Start playback");
    push_line!(out, "  backing pause                 Pause playback");
    push_line!(out, "  backing stop                  Stop playback");
    push_line!(out, "  backing begin                 Seek to the beginning");
    push_line!(out, "  backing seek <seconds>        Seek by a relative number of seconds");
    push_line!(out, "  backing gain <level>          Set backing track volume (absolute dB)");
    out
}

pub(crate) fn print_help_session() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - session commands:");
    push_line!(out, 
        "  session save <name>           Save current session (directory, or .zip if name ends in .zip)"
    );
    push_line!(out, "  session overwrite <name>      Replace an existing saved session (force)");
    push_line!(out, "  session load <name>           Load a saved session (directory or .zip)");
    out
}

pub(crate) fn print_help_disconnect() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - disconnect commands:");
    push_line!(out, "  disconnect all                Stop all audio and MIDI connections");
    push_line!(out, "  disconnect audio              Stop all audio connections");
    push_line!(out, "  disconnect midi               Stop all MIDI connections");
    out
}

pub(crate) fn print_help_exec() -> Vec<String> {
    let mut out = Vec::new();
    push_line!(out, "spaph - exec:");
    push_line!(out, 
        "  exec <script> [name=value...] Run a script file (relative to the config file folder), passing its parameters"
    );
    out
}
