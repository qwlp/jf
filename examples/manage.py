#!/usr/bin/env python3
"""Build and configure debugger examples using Python's standard library and a JDK."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent
BUILD = ROOT / ".build"
LARGE = ROOT / "large"
PROJECTS = json.loads((ROOT / "large-projects.json").read_text())
TARGETS = {
    "demo": ("Demo", None, "square", "Basic source breakpoints and locals"),
    "loops": ("JitLoops", None, "mix", "Hot arithmetic, loops, branches, registers"),
    "branches": ("BranchMaze", None, "evaluate", "Switches, overloads, caught exceptions"),
    "objects": ("ObjectGraph", None, "update", "Allocations, collections, object mutation"),
    "inspect": ("InspectCollections", None, "inspect", "Nested fields, collections, cycles, and paged arrays"),
    "threads": ("ThreadHandoff", None, "calculate", "Producer/consumer and JVM thread handoffs"),
    "gson": ("GsonWorkload", "gson", "roundTrip", "JSON parsing and serialization"),
    "lang": ("LangWorkload", "commons-lang", "process", "Text, arrays, templates, numbers"),
    "h2": ("H2Workload", "h2", "queryTotals", "Embedded SQL, transactions, joins, indexes"),
}


def java_tool(name):
    home = os.environ.get("JF_JAVA_HOME") or os.environ.get("JAVA_HOME")
    if home:
        path = Path(home) / "bin" / name
        if not path.is_file():
            raise RuntimeError(f"Missing {name} in JDK: {home}")
        return str(path)
    path = shutil.which(name)
    if path is None:
        raise RuntimeError(f"{name} is required; install a JDK or set JF_JAVA_HOME")
    return path


def jar_path(project):
    return LARGE / project["name"] / f'{project["artifact"]}-{project["version"]}.jar'


def projects_for(dependency):
    return [project for project in PROJECTS if project["name"] == dependency]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fetch_large():
    for project in PROJECTS:
        directory = LARGE / project["name"]
        directory.mkdir(parents=True, exist_ok=True)
        for filename, entry in project["files"].items():
            destination = directory / filename
            if not destination.exists() or digest(destination) != entry["sha256"]:
                print(f"Downloading {filename}", flush=True)
                temporary = destination.with_suffix(destination.suffix + ".part")
                try:
                    with urllib.request.urlopen(entry["url"], timeout=60) as response:
                        with temporary.open("wb") as output:
                            shutil.copyfileobj(response, output)
                    if digest(temporary) != entry["sha256"]:
                        raise RuntimeError(f"SHA-256 mismatch for {filename}")
                    temporary.replace(destination)
                finally:
                    temporary.unlink(missing_ok=True)
            if filename.endswith("-sources.jar") and not (directory / "src").exists():
                # The pinned archives are source trees, not executable setup scripts.
                stage = directory / "src.partial"
                stage.mkdir(exist_ok=True)
                with zipfile.ZipFile(destination) as archive:
                    for entry_info in archive.infolist():
                        relative = PurePosixPath(entry_info.filename)
                        if relative.is_absolute() or ".." in relative.parts:
                            raise RuntimeError(f"Unsafe archive path: {relative}")
                    archive.extractall(stage)
                stage.rename(directory / "src")
        sources = list((directory / "src").rglob("*.java"))
        print(f'{project["name"]} {project["version"]}: {len(sources)} Java source files')
    print("Sources and matching binaries ready in examples/large/ (gitignored).")


def source_tree():
    """Give jf a single package root for both the launchers and library sources."""
    source_root = BUILD / "sources"
    files = [(path.name, path) for path in ROOT.glob("*.java")]
    for project in PROJECTS:
        root = LARGE / project["name"] / "src"
        files.extend((str(path.relative_to(root)), path) for path in root.rglob("*.java"))
    for relative, original in files:
        destination = source_root / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        if destination.is_symlink() and destination.resolve() == original.resolve():
            continue
        if destination.exists() or destination.is_symlink():
            raise RuntimeError(f"Source path collision: {destination}")
        destination.symlink_to(original.resolve())
    return source_root


def build(include_large=False):
    projects = PROJECTS if include_large else []
    for project in projects:
        jar = jar_path(project)
        if not jar.is_file():
            raise RuntimeError("First run: python3 examples/manage.py fetch-large")
        entry = project["files"][jar.name]
        if digest(jar) != entry["sha256"]:
            raise RuntimeError(f"Changed library binary: {jar}; re-run fetch-large")
        if not (jar.parent / "src").is_dir():
            raise RuntimeError("Library sources are missing; re-run fetch-large")
    classes = BUILD / "classes"
    classes.mkdir(parents=True, exist_ok=True)
    sources = [ROOT / f"{name}.java" for name, dependency, _, _ in TARGETS.values()
               if dependency is None or include_large]
    command = [java_tool("javac"), "--release", "17", "-g", "-encoding", "UTF-8",
               "-d", str(classes)]
    if projects:
        command.extend(["-classpath", os.pathsep.join(str(jar_path(p)) for p in projects)])
    subprocess.run(command + [str(path) for path in sources], check=True)
    if include_large:
        # H2's published binary has line tables but omits locals. Compile the
        # matching parser sources into a classpath overlay with full debug info.
        h2 = projects_for("h2")[0]
        overlay = BUILD / "h2-debug"
        overlay.mkdir(parents=True, exist_ok=True)
        parser_root = jar_path(h2).parent / "src" / "org" / "h2" / "command"
        subprocess.run([
            java_tool("javac"), "--release", "17", "-g", "-encoding", "UTF-8",
            "-classpath", str(jar_path(h2)), "-sourcepath", str(BUILD / "empty-source-path"),
            "-d", str(overlay), str(parser_root / "Parser.java"),
            str(parser_root / "ParserBase.java"),
        ], check=True)
    source_tree()
    configs = {name: configuration(name) for name, (_, dep, _, _) in TARGETS.items()
               if dep is None or include_large}
    (BUILD / "targets.json").write_text(json.dumps(configs, indent=2) + "\n")
    print(f"Built {len(sources)} examples with line tables and local-variable debug info.")
    print("Use: python3 examples/manage.py target loops")


def configuration(name):
    main, dependency, method, _ = TARGETS[name]
    classpath = [BUILD / "classes"]
    if dependency == "h2":
        classpath.append(BUILD / "h2-debug")
    classpath.extend(jar_path(p) for p in projects_for(dependency))
    return {
        "classpath": os.pathsep.join(str(path) for path in classpath),
        "source_path": str(BUILD / "sources"),
        "main_class": main,
        "open_source": str(ROOT / f"{main}.java"),
        "native_method": method,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["list", "fetch-large", "build", "target", "run"])
    parser.add_argument("name", nargs="?", choices=TARGETS)
    parser.add_argument("--large", action="store_true", help="Also build the library workloads")
    options = parser.parse_args()
    if options.action in ("target", "run") and options.name is None:
        parser.error("target and run require an example name (try: list)")
    if options.action == "list":
        for name, (main_class, dependency, method, description) in TARGETS.items():
            print(f"{name:10} {main_class:16} {description}" + (" [large]" if dependency else ""))
    elif options.action == "fetch-large":
        fetch_large()
    elif options.action == "build":
        build(options.large)
    else:
        config = configuration(options.name)
        class_file = BUILD / "classes" / f'{config["main_class"]}.class'
        if not class_file.is_file():
            raise RuntimeError("First build examples: python3 examples/manage.py build"
                               + (" --large" if TARGETS[options.name][1] else ""))
        if options.action == "target":
            print(json.dumps(config, indent=2))
        else:
            subprocess.run([java_tool("java"), "-cp", config["classpath"],
                            config["main_class"]], check=True, timeout=60)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile) as error:
        print(f"Error: {error}", file=sys.stderr)
        sys.exit(1)
