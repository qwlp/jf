import com.sun.jdi.*;
import com.sun.jdi.connect.*;
import com.sun.jdi.event.*;
import com.sun.jdi.request.*;
import java.io.*;
import java.net.*;
import java.nio.channels.*;
import java.nio.charset.StandardCharsets;
import java.util.*;

/** Owns the JDI connection; stdout is exclusively framed JSON, never target output. */
public final class JfDebugger {
    private final JfInspector inspector = new JfInspector();
    private final Map<String, List<BreakpointRequest>> breakpoints = new LinkedHashMap<>();
    private final Set<String> watchedClasses = new HashSet<>();
    private final Map<String, ExceptionRequest> exceptions = new LinkedHashMap<>();
    private VirtualMachine vm;
    private Process process;
    private ThreadReference thread;
    private int frame;
    private boolean paused;
    private boolean closed;
    private boolean attached;
    private String active = "run";
    private final String classpath, target;
    private static final Object OUTPUT = new Object();

    private JfDebugger(String classpath, String target) { this.classpath = classpath; this.target = target; }
    private static void emit(String command, String text, Object state, boolean complete) {
        synchronized (OUTPUT) {
            System.out.println(JfInspector.json(JfInspector.obj("command", command, "text", text,
                "state", state, "complete", complete)));
            System.out.flush();
        }
    }
    public static void main(String[] args) throws Exception {
        JfDebugger debugger = new JfDebugger(args[1], args[2]);
        try (ServerSocketChannel server = ServerSocketChannel.open(StandardProtocolFamily.UNIX)) {
            server.bind(UnixDomainSocketAddress.of(args[0]));
            Thread inspection = new Thread(() -> {
                try (SocketChannel socket = server.accept()) {
                    debugger.inspector.serve(Channels.newInputStream(socket), Channels.newOutputStream(socket));
                } catch (IOException ignored) { }
            }, "jf-inspection");
            inspection.setDaemon(true); inspection.start();
            if (Boolean.parseBoolean(args[3])) debugger.attach();
            emit("startup", "JDI debugger ready", debugger.state("ready"), false);
            DataInputStream input = new DataInputStream(new BufferedInputStream(System.in));
            while (true) {
                String command;
                try { command = readString(input); } catch (EOFException end) { break; }
                debugger.execute(command);
            }
        } finally { debugger.close(); }
    }
    private static String readString(DataInputStream in) throws IOException {
        int length = in.readInt();
        if (length < 0 || length > 1024 * 1024) throw new IOException("Invalid command size");
        byte[] bytes = new byte[length]; in.readFully(bytes);
        return new String(bytes, StandardCharsets.UTF_8);
    }
    private synchronized void attach() throws Exception {
        AttachingConnector connector = Bootstrap.virtualMachineManager().attachingConnectors().stream()
            .filter(c -> c.name().equals("com.sun.jdi.SocketAttach")).findFirst().orElseThrow();
        Map<String, Connector.Argument> args = connector.defaultArguments();
        int colon = target.lastIndexOf(':');
        args.get("hostname").setValue(colon < 0 ? "127.0.0.1" : target.substring(0, colon));
        args.get("port").setValue(colon < 0 ? target : target.substring(colon + 1));
        args.get("timeout").setValue("10000");
        vm = connector.attach(args); attached = true;
        thread = vm.allThreads().stream().filter(ThreadReference::isSuspended).findFirst().orElse(null);
        paused = thread != null;
        initialize();
    }
    private static int safeFrames(ThreadReference t) {
        try { return t.frameCount(); } catch (Exception ignored) { return 0; }
    }
    private void launch() throws Exception {
        ListeningConnector connector = Bootstrap.virtualMachineManager().listeningConnectors().stream()
            .filter(c -> c.name().equals("com.sun.jdi.SocketListen")).findFirst().orElseThrow();
        Map<String, Connector.Argument> args = connector.defaultArguments();
        args.get("localAddress").setValue("127.0.0.1");
        args.get("port").setValue("0");
        args.get("timeout").setValue("10000");
        String address = connector.startListening(args);
        try {
            process = new ProcessBuilder(System.getProperty("java.home") + "/bin/java",
                "-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address=" + address,
                "-cp", classpath, target).start();
            pump(process.getInputStream()); pump(process.getErrorStream());
            vm = connector.accept(args);
        } catch (Exception error) {
            if (process != null) process.destroyForcibly();
            throw error;
        } finally { connector.stopListening(args); }
        initialize();
    }
    private void initialize() {
        inspector.vm = vm;
        for (String key : breakpoints.keySet()) watchClass(breakpointClass(key));
        for (String name : exceptions.keySet()) watchClass(name);
        for (ReferenceType type : vm.allClasses()) {
            if (exceptions.containsKey(type.name())) bindException(type);
            for (String key : breakpoints.keySet()) {
                try { bind(key, type); } catch (Exception error) { emit("error", error.toString(), JfInspector.obj("kind", "error"), false); }
            }
        }
        Thread events = new Thread(this::events, "jf-jdi-events"); events.setDaemon(true); events.start();
    }
    private static void pump(InputStream stream) {
        Thread worker = new Thread(() -> {
            try (Reader reader = new InputStreamReader(stream, StandardCharsets.UTF_8)) {
                char[] buffer = new char[4096]; int n;
                while ((n = reader.read(buffer)) >= 0) emit("stream", new String(buffer, 0, n), null, false);
            } catch (IOException ignored) { }
        }, "jf-target-output"); worker.setDaemon(true); worker.start();
    }
    private void events() {
        try {
            while (true) {
                EventSet set = vm.eventQueue().remove();
                synchronized (this) {
                    boolean stop = false;
                    for (Event event : set) {
                        if (event instanceof VMDeathEvent || event instanceof VMDisconnectEvent) {
                            if (!closed) { closed = true; paused = false; emit("exit", "Application finished", state("exited"), false); }
                            return;
                        }
                        if (event instanceof VMStartEvent start && attached) {
                            thread = start.thread(); frame = 0; paused = true; stop = true;
                        } else if (event instanceof ClassPrepareEvent prepared) {
                            for (String key : breakpoints.keySet()) {
                                try { bind(key, prepared.referenceType()); }
                                catch (Exception error) { emit("error", error.toString(), JfInspector.obj("kind", "error"), false); }
                            }
                            if (exceptions.containsKey(prepared.referenceType().name())) bindException(prepared.referenceType());
                        } else if (event instanceof LocatableEvent located) {
                            thread = located.thread(); frame = 0; paused = true; stop = true;
                            for (StepRequest request : new ArrayList<>(vm.eventRequestManager().stepRequests()))
                                vm.eventRequestManager().deleteEventRequest(request);
                            emit(active, event instanceof BreakpointEvent ? "Breakpoint hit" : event instanceof ExceptionEvent ? "Exception caught" : "Step completed", state("paused"), false);
                        }
                    }
                    if (!stop) set.resume();
                }
            }
        } catch (VMDisconnectedException ignored) {
            synchronized (this) { if (!closed) { closed = true; paused = false; emit("exit", "Application finished", state("exited"), false); } }
        } catch (Exception error) {
            emit("error", error.toString(), JfInspector.obj("kind", "error"), false);
        }
    }
    private void requirePause() {
        if (vm == null || !paused || thread == null) throw new IllegalStateException("Pause execution first");
    }
    private StackFrame currentFrame() throws Exception { requirePause(); return thread.frame(frame); }
    private Map<String, Object> location(Location location) {
        return JfInspector.obj("class", location.declaringType().name(), "method", location.method().name(),
            "line", Math.max(0, location.lineNumber()), "bci", location.codeIndex() < 0 ? null : location.codeIndex());
    }
    private Map<String, Object> state(String kind) {
        Map<String, Object> result = JfInspector.obj("kind", kind, "thread", thread == null ? "" : Long.toString(thread.uniqueID()),
            "frame", frame + 1, "breakpoints", new ArrayList<>(breakpoints.keySet()));
        if (paused && thread != null && List.of("ready", "paused", "frame").contains(kind)) {
            try {
                List<Object> frames = new ArrayList<>(); int index = 1;
                for (StackFrame f : thread.frames()) {
                    Map<String, Object> item = location(f.location()); item.put("index", index++);
                    String source; try { source = f.location().sourceName(); } catch (AbsentInformationException e) { source = "Unknown source"; }
                    item.put("description", f.location().declaringType().name() + "." + f.location().method().name()
                        + " (" + source + ":" + f.location().lineNumber() + ")"); frames.add(item);
                }
                result.put("stack", frames);
                result.put("location", location(thread.frame(frame).location()));
            } catch (Exception ignored) { }
        }
        return result;
    }
    private static String breakpointClass(String key) {
        int colon = key.lastIndexOf(':');
        return colon >= 0 ? key.substring(0, colon) : key.substring(0, key.lastIndexOf('.'));
    }
    private void watchClass(String name) {
        if (vm == null || !watchedClasses.add(name)) return;
        ClassPrepareRequest prepare = vm.eventRequestManager().createClassPrepareRequest();
        prepare.addClassFilter(name); prepare.setSuspendPolicy(EventRequest.SUSPEND_ALL); prepare.enable();
    }
    private boolean bind(String key, ReferenceType type) throws Exception {
        int colon = key.lastIndexOf(':');
        String className = breakpointClass(key);
        if (!type.name().equals(className)) return false;
        List<Location> locations;
        if (colon >= 0) locations = type.locationsOfLine(Integer.parseInt(key.substring(colon + 1)));
        else {
            String methodName = key.substring(key.lastIndexOf('.') + 1);
            locations = type.methodsByName(methodName).stream().filter(m -> !m.isAbstract() && !m.isNative()).map(Method::location).toList();
        }
        if (locations.isEmpty()) throw new IllegalArgumentException("No code at " + key);
        for (Location location : locations) {
            List<BreakpointRequest> requests = breakpoints.get(key);
            if (requests.stream().anyMatch(r -> r.location().equals(location))) continue;
            BreakpointRequest request = vm.eventRequestManager().createBreakpointRequest(location);
            request.setSuspendPolicy(EventRequest.SUSPEND_ALL); request.enable(); requests.add(request);
        }
        return true;
    }
    private void bindException(ReferenceType type) {
        if (exceptions.get(type.name()) != null) return;
        ExceptionRequest request = vm.eventRequestManager().createExceptionRequest(type, true, true);
        request.setSuspendPolicy(EventRequest.SUSPEND_ALL); request.enable(); exceptions.put(type.name(), request);
    }
    private synchronized void execute(String command) {
        String text = ""; String kind = "update";
        try {
            if (closed) throw new IllegalStateException("Session has ended");
            if (command.startsWith("stop at ") || command.startsWith("stop in ")) {
                String key = command.substring(8).trim();
                // Validate before registering, including when the class has not loaded yet.
                if (command.startsWith("stop at ")) {
                    int colon = key.lastIndexOf(':');
                    if (colon < 1 || Integer.parseInt(key.substring(colon + 1)) < 1) throw new IllegalArgumentException("Use stop at Class:line");
                } else if (key.lastIndexOf('.') < 1) throw new IllegalArgumentException("Use stop in Class.method");
                breakpoints.computeIfAbsent(key, ignored -> new ArrayList<>());
                watchClass(breakpointClass(key));
                boolean bound = false;
                if (vm != null) for (ReferenceType type : vm.allClasses()) bound |= bind(key, type);
                text = bound ? "Set breakpoint " + key : "Deferring breakpoint " + key;
            } else if (command.startsWith("clear ")) {
                List<BreakpointRequest> requests = breakpoints.remove(command.substring(6).trim());
                if (requests != null && vm != null) vm.eventRequestManager().deleteEventRequests(requests);
                text = "Breakpoint removed";
            } else if (command.equals("stop")) text = String.join("\n", breakpoints.keySet());
            else if (command.equals("run") || command.equals("cont")) {
                active = command;
                if (vm == null) launch(); else {
                    requirePause(); paused = false; thread = null; vm.resume();
                }
                kind = "running";
            } else if (List.of("step", "next", "step up", "stepi").contains(command)) {
                requirePause();
                int depth = command.equals("next") ? StepRequest.STEP_OVER : command.equals("step up") ? StepRequest.STEP_OUT : StepRequest.STEP_INTO;
                StepRequest request = vm.eventRequestManager().createStepRequest(thread,
                    command.equals("stepi") ? StepRequest.STEP_MIN : StepRequest.STEP_LINE, depth);
                request.addCountFilter(1); request.setSuspendPolicy(EventRequest.SUSPEND_ALL); request.enable();
                active = command; paused = false; thread = null; frame = 0; vm.resume(); kind = "running";
            } else if (command.equals("suspend")) {
                if (vm == null || paused) throw new IllegalStateException("Target is not running");
                vm.suspend(); thread = vm.allThreads().stream().filter(t -> safeFrames(t) > 0 && t.name().equals("main")).findFirst()
                    .orElseGet(() -> vm.allThreads().stream().filter(t -> safeFrames(t) > 0).findFirst().orElse(null));
                paused = true; frame = 0; kind = "paused";
            } else if (command.startsWith("up") || command.startsWith("down")) {
                requirePause(); String[] parts = command.split("\\s+");
                int count = parts.length > 1 ? Integer.parseInt(parts[1]) : 1;
                int next = frame + (parts[0].equals("up") ? count : -count);
                if (count < 0 || next < 0 || next >= thread.frameCount()) throw new IllegalArgumentException("Frame out of range");
                frame = next; kind = "frame";
            } else if (command.startsWith("thread ")) {
                requirePause(); String id = command.substring(7).trim();
                List<ThreadReference> matches = vm.allThreads().stream().filter(t -> Long.toString(t.uniqueID()).equals(id) || t.name().equals(id)).toList();
                if (matches.size() != 1 || !matches.get(0).isSuspended() || safeFrames(matches.get(0)) == 0) throw new IllegalArgumentException("Select a suspended thread with a frame");
                thread = matches.get(0); frame = 0; kind = "frame";
            } else if (command.equals("threads")) {
                List<Object> threads = new ArrayList<>();
                if (vm != null) for (ThreadReference t : vm.allThreads()) threads.add(JfInspector.obj("id", Long.toString(t.uniqueID()), "name", t.name() + (t.isSuspended() ? " (suspended)" : " (running)")));
                Map<String,Object> state = state("threads"); state.put("threads", threads);
                emit(command, text, state, true); return;
            } else if (command.equals("where") || command.equals("wherei")) { requirePause(); kind = "frame"; }
            else if (command.equals("locals")) {
                StackFrame f = currentFrame();
                List<String> locals = new ArrayList<>();
                for (LocalVariable variable : f.visibleVariables()) locals.add(variable.name() + " = " + f.getValue(variable));
                text = String.join("\n", locals);
            } else if (command.startsWith("print ") || command.startsWith("dump ")) {
                synchronized (inspector) { inspector.frame = currentFrame(); text = String.valueOf(inspector.evaluate(command.substring(command.indexOf(' ') + 1))); }
            } else if (command.startsWith("catch ")) {
                String name = command.substring(6).trim();
                if (name.isEmpty()) throw new IllegalArgumentException("Use catch ExceptionClass");
                exceptions.putIfAbsent(name, null);
                watchClass(name);
                if (vm != null) for (ReferenceType type : vm.classesByName(name)) bindException(type);
                text = "Exception request set for " + name;
            } else if (command.equals("help")) text = "run, cont, suspend, next, step, stepi, step up, stop at Class:line, stop in Class.method, clear Class:line, stop, threads, thread id, where, wherei, up [n], down [n], locals, print path, dump path, catch Class, help. Expressions inspect fields/indexes without invoking methods.";
            else throw new IllegalArgumentException("Unsupported command. Use help for the JDI console commands.");
            emit(command, text, state(kind), true);
        } catch (Exception error) { emit(command, error.toString(), state("error"), true); }
    }
    private synchronized void close() {
        if (vm == null || closed) { if (process != null && process.isAlive()) process.destroy(); return; }
        closed = true;
        try { if (attached) vm.dispose(); else vm.exit(0); } catch (VMDisconnectedException ignored) { }
        if (process != null && process.isAlive()) process.destroy();
    }
}
