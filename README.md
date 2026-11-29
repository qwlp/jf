# jf

A Rust/GPUI Java debugger with its own JDI backend and structured object inspection and bytecode disassembly through `javap`. It uses your active Omarchy colors and font, including live theme/font updates.

```sh
javac -g examples/Demo.java
cargo run
```

More test programs, including JIT loops, switches, object mutation, threads, and Gson/Commons Lang/H2 workloads, are in [examples/README.md](examples/README.md). Run `python3 examples/manage.py build --large` to build all launchers after fetching the libraries with `python3 examples/manage.py fetch-large`. Large source downloads and generated outputs are gitignored.

Click the **gutter beside a source line** to toggle a breakpoint. Red means selected/accepted; amber means awaiting acceptance from the debugger. Breakpoints can be selected before launch and survive session restarts. **Targets → Launch Java** installs them and runs the target with Java watches and locals. **Run / F5** honors selected source breakpoints by launching Java debugging. With no source breakpoints it starts native debugging and opens Native Assembly; during an active session, F5 continues that session. The sidebar lists breakpoints and lets you remove them.

The default workspace has source above a persistent disassembly view on the left, with Targets, inspection, and Call Stack panes on the right. Omarchy colors and font remain active.

Drag any tab onto another pane. Drop in the center to add it to that pane's tabs, or on a highlighted edge to create a new horizontal or vertical split. Drop onto another tab to reorder it. Empty panes collapse; every splitter can be resized. Tab strips scroll horizontally and automatically reveal the active tab. **Window → Reset to default panels** restores the default arrangement.

The layout saves automatically to `.jf/layout.json` in the project working directory, including pane splits, sizes, tab order, and active tabs. It restores on the next launch from that directory. Saves use an atomic rename. This saves the window arrangement, not target settings or breakpoint definitions.

Disassembly loads automatically and highlights the exact method and JVM bytecode offset (BCI) reported by JDI. It follows source stepping, loop branches, method entry, and selected stack frames. **Ctrl+F11**, the Instruction button, or **Control → Step Instruction** executes one bytecode instruction. Source and disassembly have independent scroll positions and execution-marker animations; moving either tab preserves its debugger state.

With no source breakpoints selected, press **Run / F5** to start a native session and show Native Assembly automatically. **Targets → Launch native JIT** also starts one. The pane shows the live machine-code addresses, instruction bytes, assembly, source/BCI annotations where HotSpot supplies them, and CPU registers. Its arrow follows the actual stopped instruction pointer. Nearby steps keep the listing and viewport stationary; scrolling follows only near an edge. Manual scrolling pauses following, and **Follow** returns to the live PC. The previous-stop marker and instruction summary retain context across branches and calls. Registers highlight changes until the next step, with before/after values on hover. **Bytes** reveals instruction bytes; full addresses are available on hover over the compact method offsets. **F11 / Ctrl+F11** executes one CPU instruction; **F10** executes one instruction while stepping over native calls. **F5** continues and **F6** pauses. Text zoom applies to this pane too.

Native launch uses an in-process Linux/x64 `ptrace` debugger and the Rust iced-x86 decoder. It does not launch GDB or an external disassembler. It requires a C compiler (`cc`) and a HotSpot JDK 24+ with `javac`, `jar`, and JVMTI headers. jf discovers complete JDKs from `PATH`, `JAVA_HOME`, and `/usr/lib/jvm`, choosing the newest compatible version for execution, debugging, and bytecode disassembly. `JF_JAVA_HOME` selects a specific JDK.

The small JVMTI and Java agents are built in a private temporary directory and removed when the session ends. They capture compilation IDs, bytes, address maps, and unload events. Native mode forces C2 compilation of the selected class (`-Xcomp`, `-Xbatch`, `compileonly`), disables inlining of its methods, and inserts a four-byte entry rendezvous into its ordinary methods in memory. Your class files remain unchanged; displayed BCIs are translated back to the original bytecode. These settings favor inspectable methods and change normal JVM compilation behavior.

Native controls use icons with hover labels:

| Control | Behavior |
| --- | --- |
| Assembly gutter dot | Toggle an instruction breakpoint; it re-arms after stepping |
| Target | Run to the selected instruction · Ctrl+Enter |
| Line arrow | Next mapped Java source line · Ctrl+F10 |
| Exit arrow | Run until compiled Java code is reached again · Alt+F11 |
| Layers | Browse methods and compilation versions; enter a method name and use play to run to it, or refresh to restart there |
| Eye / code / terminal | Follow PC / show bytes / show registers |
| Lock | Keep sibling JVM threads stopped during execution; unlock when a call needs them |

The method field defaults to `main` and accepts a name such as `square` or a name plus descriptor such as `square(I)I`. Return-to-Java and next-line navigation use temporary native breakpoints on loaded mappings. They can reach program exit if execution never re-enters the requested compiled code. CPU stepping runs one instruction of the selected thread; other JVM threads stop for inspection, and normal continuation allows them to run unless locked.

Source breakpoints in explicit native mode bind where a native source mapping exists. Uncompiled or optimized-away lines remain visibly unmapped, with a tooltip explaining the state; bindings update as code loads or unloads. Run/F5 with source breakpoints still chooses Java debugging for exact Java line semantics. Java watches/locals and attach use Java sessions. **Targets → Launch native JIT** selects native mode explicitly.

The layers browser distinguishes newer, older-but-loaded, and unloaded compilations. It decodes captured bytes for historical inspection and disables execution against unloaded versions. Instruction breakpoints and temporary targets are associated with compilation IDs, so recycled code addresses cannot silently reactivate an old breakpoint. After program exit, assembly and register values are marked as the last snapshot; versions remain inspectable, and the restart icon/F5 starts again.

Watch, Locals, Output, and Breakpoints can each be docked anywhere, as can Source, Disassembly, Targets, Call Stack, and Threads. Inspection values stay on one line with measured ellipsis truncation and full-value hover tooltips.

Watch and Locals show expandable **Name / Value / Type** trees. Objects expose instance fields, including private and inherited fields; hover for declared/generic types, declaring class, modifiers, object identity, and the previous value when it changes. Arrays and common JDK lists show indexed elements and sizes; maps show expandable key/value entries; sets and Optional have logical views too. Collection internals are under **Fields**, and static fields have a separate branch. Large values load 32 children at a time; the plus row loads another page. Circular references link back to the existing identity rather than expanding forever. Expanded branches refresh after steps and frame selection. Changed values remain highlighted until the next refresh; values dim while running and after exit.

Java debugging and inspection share a standalone Java helper that owns the public JDI connection. The Rust UI receives structured JSON events for execution state, source/BCI locations, frames, threads, and breakpoints. Target output is carried separately from control events, so printed text cannot impersonate a debugger prompt. It reads suspended values without invoking target methods, `toString()`, or bean getters. Watches support local/field paths and array or supported-list indexes, such as `people[0].name`. Console `print` and `dump` use the same read-only expression evaluator; method invocation is unsupported. Unrecognized collection implementations fall back to ordinary fields. The helper requires a complete JDK 17+; it and its private local IPC directory are built for the session and removed afterward. Native mode continues to show CPU registers rather than Java objects.

Click a call-stack row to select its Java frame and refresh inspection values. Click a thread row to change the current thread. Add expressions from the Watch tab; the row's close icon removes them. The Breakpoints table shows whether each breakpoint is enabled, pending, or bound. SVG icons, hover feedback, pane-focus accents, and Omarchy colors and font remain in use. The execution marker glides between nearby lines and leaves a short trail; larger jumps snap into place. Source following eases near viewport edges and yields immediately to manual scrolling. Changed inspector values highlight with before/after details on hover. Transitions retarget from the displayed position during rapid stepping; they never delay commands.

Use **Targets → Configure target…** (or click the target row) to edit classpath, source path, and main class/attach address. **File → Open file… / Ctrl+O** opens a themed file browser with folder navigation, filename filtering, Java/all-file and hidden-file toggles. Double-click a file or select it and press Enter. Arrow keys select entries, Alt+Up goes to the parent folder, Alt+Left goes back, Ctrl+L focuses the location field, Ctrl+F focuses the filter, and Escape cancels. Built example launchers select their matching target settings automatically when no session is active. **File → Open path…** retains the direct path field. Gutter breakpoints use the open file's package and class. **Tab → Disassembly** invokes javap. **Panel → Output** opens the command console. Escape closes a menu. The bottom bar uses status and source-location icons; hover them for details.

| Key | Action |
| --- | --- |
| Ctrl+O | Open file dialog |
| F5 | Run to source breakpoints, otherwise start native debugging; continue an active session |
| F10 | Native instruction over calls / Java source step over |
| F11 | Native CPU instruction / Java source step into |
| Ctrl+F11 | Native CPU instruction / Java bytecode instruction |
| Shift+F11 | Java step out / native return to mapped Java code |
| Ctrl+F10 | Next mapped Java line in native mode |
| Alt+F11 | Return from runtime code to compiled Java |
| Ctrl+Enter | Run to selected native instruction |
| F6 | Suspend |
| Ctrl++ / Ctrl+= | Zoom source and disassembly in |
| Ctrl+- | Zoom source and disassembly out |
| Ctrl+mouse wheel | Zoom source and disassembly |
| Ctrl+0 | Reset text zoom |
| Enter in source path | Open source |
| Enter in watch field | Add watch |
| Enter elsewhere | Send console command |

To attach to a separately launched target:

```sh
java -agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:5005 -cp examples Demo
```

Set the target in **Targets → Configure target…** to `127.0.0.1:5005`, click **Attach**, then continue. Use a JDK that includes `java`, `javac`, and `javap`; `jdb` is not required. Build with debug information (`javac -g`) to inspect locals. Linux requires GPUI's build dependencies and a graphical session with GPU support.

The console uses jf's own commands. Use `help` to list them: `run`, `cont`, `suspend`, `next`, `step`, `stepi`, `step up`, `stop at Class:line`, `stop in Class.method`, `clear Class:line`, `stop`, `threads`, `thread <id>`, `where`, `wherei`, `up [n]`, `down [n]`, `locals`, `print object.field`, `dump object`, and `catch java.lang.Exception`. Exception requests stop on caught and uncaught instances of the specified exception type and its subclasses. Target output streams into the console while the program runs. Arbitrary Java expressions, method calls, value mutation, field watchpoints, and other jdb-specific console commands are unsupported.

Stepping takes priority over queued inspection requests. Each pause refreshes locals, stack, and watches; **Refresh** also queries threads and breakpoints. The source editor renders only visible rows and keeps the execution line in view. The toolbar reports step elapsed time. Development builds optimize GPUI, layout, and text shaping for interactive use.

This remains an early debugger frontend. Java launch, attach, stepping, breakpoints, frames, threads, and object inspection use JDI directly; no jdb subprocess or prompt parsing remains. Exception breakpoints use the console. The JDI helper sources are embedded and compiled with `javac` into a private temporary directory per session; Java debugging still requires a full JDK 17+. Closing a launched session terminates its target; closing an attached session detaches and leaves the external JVM alive. Source files are followed automatically when available under the configured source root; they can also be opened manually. Source gutter class inference handles top-level classes; use console commands for inner classes. There is no launch-argument editor or saved session configuration yet. The Disassembly tab shows JVM bytecode; Native Assembly shows live JIT/runtime instructions in native sessions. For interactive target stdin, launch separately and attach.

Validation:

```sh
cargo check
cargo test
javac -g examples/Demo.java
cargo run -- --smoke-test
cargo run -- --native-smoke-test
python3 examples/manage.py build
cargo run -- --inspection-smoke-test
```

Tests need permission to open a local JDWP socket and trace a child JVM with `ptrace`. JDI integration tests cover launch, attach/detach, pending and removed breakpoints, source/instruction stepping, frame selection, pause/resume, exception filtering, error recovery, and exit. The native integration test checks instruction addresses, actual register PC values, source/bytecode mapping, and target exit; the native UI smoke check also exercises zoom, docking, and shutdown. The JDI integration check verifies private/inherited fields, collection elements, Unicode strings, cycle detection, 10,000-element array pagination, caller/callee frames, and that inspection does not invoke `toString()`. The inspector UI smoke check writes `/tmp/jf-inspection-ui-smoke.txt` on success. The display-backed smoke check exercises the application's gutter state transitions, launch with selected breakpoints, locals, source stepping, actual BCI synchronization, instruction stepping, docking transitions, animation feedback, disassembly, and session shutdown. It exits automatically and writes `/tmp/jf-ui-smoke.txt` on success. It does not simulate physical mouse events. `cargo test` also includes a GPUI pointer-event test that drags tabs between panes and into an edge split, plus a layout save/restore round trip.

`vendor/xattr` patches an obsolete Linux constant alias in a GPUI dependency and includes its upstream licenses. The input widget is adapted from GPUI's Apache-2.0 example; see THIRD_PARTY.md.
