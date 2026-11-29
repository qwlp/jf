# Debugger playground

Nine runnable targets: the original Demo, five focused programs, and three workloads backed by real Java libraries. All are finite, run without arguments, and print a checksum. H2 uses an in-memory database and does not write a database file or start a server.

## Build and choose a target

From the jf project directory:

```sh
# Small examples only; no downloads or Maven needed.
python3 examples/manage.py build
python3 examples/manage.py list
python3 examples/manage.py run loops
python3 examples/manage.py target loops

# Download matching library binaries and full library sources, then build everything.
python3 examples/manage.py fetch-large
python3 examples/manage.py build --large
python3 examples/manage.py run h2
python3 examples/manage.py target h2
```

Requires Python 3.9+ and a JDK 17+ to build/run. Native debugging still needs JDK 24+. The script honors `JF_JAVA_HOME`, then `JAVA_HOME`, then `PATH`; jf has its own compatible-JDK discovery. Launchers compile with `--release 17 -g`, including source lines and local-variable tables. There are no Python packages to install.

After building, opening a launcher such as `examples/GsonWorkload.java` through **File → Open file… / Ctrl+O** selects its matching launch settings automatically when no session is active. The Targets panel updates to that class, and disassembly uses its classpath. Opening source during a live session preserves that session's target. When switching example targets, previous target breakpoints and watches are cleared.

`target NAME` also prints the values for manual configuration through **Targets → Configure target…**:

1. Copy `classpath`, `source_path`, and `main_class` into Classpath, Source path, and Main class.
2. Open the `open_source` file through **File → Open file… / Ctrl+O**.
3. For Java source stepping and locals, select a source breakpoint and press **F5**, or use **Targets → Launch Java**.
4. For native assembly, use **Targets → Launch native JIT**. Open the layers icon, enter the suggested `native_method`, and use the restart icon to start there. Alternatively, use play to run to that method from the current pause.

The generated `examples/.build/targets.json` contains all built target configurations; jf matches explicitly opened launcher files against it. All paths printed by the script are absolute, so they also work if jf starts in another working directory.

## Focused examples

| Target | Main class | Suggested native method | What to inspect |
| --- | --- | --- | --- |
| `demo` | `Demo` | `square` | Basic breakpoint acceptance, locals, source/bytecode stepping |
| `loops` | `JitLoops` | `mix` | Arithmetic, branches, register changes, backwards loop jumps |
| `branches` | `BranchMaze` | `evaluate` | Dense/sparse switches, caught exceptions, overloaded methods |
| `objects` | `ObjectGraph` | `update` | Changing balances and history lists, allocations, sorting |
| `inspect` | `InspectCollections` | `inspect` | Nested objects, private/inherited fields, cyclic references, maps, and a 4096-item array |
| `threads` | `ThreadHandoff` | `calculate` | Producer/consumer handoffs and JVM threads |

For overload selection, try `transform(I)I` and `transform(II)I` in BranchMaze's native method field. The exception path deliberately receives negative inputs. For threads, leave the lock icon **off** so the producer and consumer can make progress. The existing native UI does not provide a general thread picker.

Native mode currently instruments and forces compilation of the **main target class**. Thus `mix`, `evaluate`, `update`, and `calculate` have native/source mappings; `ObjectGraph$Account` and library/JDK methods do not receive the same treatment. F11 can enter runtime code, while F10 steps over calls. Use the return-to-Java icon to reach mapped code again.

## Larger codebases

| Target | Library source release | Workload | Library breakpoint to try in Java mode |
| --- | --- | --- | --- |
| `gson` | [Gson 2.11.0](https://github.com/google/gson/tree/gson-parent-2.11.0) | Parse JSON, deserialize objects, mutate trees, serialize | `stop in com.google.gson.JsonParser.parseString(java.lang.String)` |
| `lang` | [Commons Lang 3.17.0](https://github.com/apache/commons-lang/tree/rel/commons-lang-3.17.0) | Strings, arrays, template substitution, numeric parsing | `stop in org.apache.commons.lang3.StringUtils.abbreviate(java.lang.String,int)` |
| `h2` | [H2 2.3.232](https://github.com/h2database/h2database/tree/version-2.3.232) | SQL parser, indexed joins, aggregation, transactions | `stop in org.h2.command.Parser.prepareCommand(java.lang.String)` |

The setup script fetches pinned **published source releases and matching binary JARs** from Maven Central, rather than entire Git histories or upstream test/build infrastructure. There are 84 Gson, 249 Commons Lang, and 835 H2 Java source files. These versions are fixed test fixtures, not a promise of the latest dependency versions. SHA-256 hashes and URLs are tracked in `large-projects.json`; repeat fetches verify the downloads and reuse matching files.

Use **Java mode** to step into library internals. You can put the method breakpoint above into the console while paused in the launcher, then continue. The generated single source root includes both launchers and library packages, so source following can find them. Gson and Commons Lang include local-variable debug information. H2's published binary omits locals, so `build --large` rebuilds its matching `Parser` and `ParserBase` sources with `-g` into `examples/.build/h2-debug/`, placed before the JAR on the H2 classpath. Parser locals are therefore available; other H2 classes retain the published debug information. The launchers' own locals are built with full debug information.

In native mode, GsonWorkload, LangWorkload, and H2Workload provide real, larger execution contexts, but only the launcher class is forced to compile and mapped. This setup does not extend native instrumentation to every library class. Useful native entry methods are `roundTrip`, `process`, and `queryTotals` respectively.

## Files and cleanup

- `examples/*.java`, `manage.py`, this guide, and the small download manifest are repository files.
- `examples/large/` holds all downloaded JARs and extracted library sources and licenses. The whole directory is gitignored (about 20 MB extracted).
- `examples/.build/` holds compiled launchers, H2 parser classes with debug information, generated target configurations, and source links. It is gitignored too.
- `examples/.build/sources/` links to the original launchers and extracted library files; edits through those links edit the originals. Re-run `build --large` after editing a launcher. Changing library sources requires rebuilding that library separately; the published JAR will not change automatically.

Deleting `examples/.build/` removes generated outputs. Deleting `examples/large/` removes the downloaded codebases; `fetch-large` restores them. Upstream source licenses and notices remain in their respective downloaded archives/source trees.

For the expandable Watch/Locals inspector, open `InspectCollections.java` in Java mode and break on the `int age = ...` line inside `inspect`. Expand `people → [0]` for fields and tags, `metadata` for key/value entries, and `scores` for paged elements. Try watches `people[0].name`, `people[0].age`, and `scores[3]`. Continue to the next breakpoint to see age, status, and array changes. Native mode still provides CPU registers rather than Java object inspection.
