import com.sun.jdi.*;
import java.io.*;
import java.lang.instrument.Instrumentation;
import java.net.*;
import java.nio.channels.*;
import java.nio.file.*;
import java.util.*;

/** Runs inside jdb and uses its existing public JDI connection. Never invokes target methods. */
public final class JfInspector {
    private final Map<String, Handle> handles = new HashMap<>();
    private long epoch;
    private StackFrame frame;
    private VirtualMachine vm;
    private static final int PAGE = 32;
    private static final int MAX_NODES = 8192;

    private record Handle(Value value, String declared, Set<Long> ancestors, int depth,
                          boolean entry, Value mapKey,
                          Value mapValue, ReferenceType statics, boolean fields) {
        static Handle value(Value value, String declared, Set<Long> parents, int depth) {
            return new Handle(value, declared, parents, depth, false, null, null, null, false);
        }
    }
    private record Shape(String kind, int count, ObjectReference object, ArrayReference array,
                         int head, List<Value> inline) {}

    public static void premain(String path, Instrumentation ignored) throws Exception {
        ServerSocketChannel server = ServerSocketChannel.open(StandardProtocolFamily.UNIX);
        server.bind(UnixDomainSocketAddress.of(path));
        Thread worker = new Thread(() -> {
            try (server; SocketChannel socket = server.accept()) {
                new JfInspector().serve(Channels.newInputStream(socket), Channels.newOutputStream(socket));
            } catch (IOException ignoredError) { /* Closing jdb closes its inspector too. */ }
        }, "jf-object-inspector");
        worker.setDaemon(true);
        worker.start();
    }

    private void serve(InputStream input, OutputStream output) throws IOException {
        DataInputStream in = new DataInputStream(new BufferedInputStream(input));
        DataOutputStream out = new DataOutputStream(new BufferedOutputStream(output));
        while (true) {
            int action;
            try { action = in.readUnsignedByte(); } catch (EOFException end) { return; }
            long requestEpoch = in.readLong();
            int depth = in.readInt();
            int start = in.readInt();
            String thread = readString(in);
            String id = readString(in);
            int count = in.readInt();
            if (count < 0 || count > 512) throw new IOException("Too many watches");
            List<String> watches = new ArrayList<>();
            for (int i = 0; i < count; i++) watches.add(readString(in));
            Map<String, Object> reply = obj("epoch", requestEpoch, "id", id, "start", start);
            try {
                if (action == 1) {
                    epoch = requestEpoch;
                    handles.clear();
                    List<VirtualMachine> machines = Bootstrap.virtualMachineManager().connectedVirtualMachines();
                    if (machines.isEmpty()) throw new IllegalStateException("No connected Java target");
                    vm = machines.get(0);
                    List<ThreadReference> threads = vm.allThreads().stream()
                        .filter(t -> t.name().equals(thread) && t.isSuspended()).toList();
                    if (threads.size() != 1) throw new IllegalStateException(
                        threads.isEmpty() ? "No suspended frame for " + thread : "Thread name is ambiguous: " + thread);
                    frame = threads.get(0).frame(depth);
                    List<Object> locals = new ArrayList<>();
                    ObjectReference self = frame.thisObject();
                    if (self != null) locals.add(node("local:this", "this", self, self.referenceType().name(), Set.of(), 0, "This object"));
                    try {
                        List<LocalVariable> variables = frame.visibleVariables();
                        Map<LocalVariable, Value> values = frame.getValues(variables);
                        for (LocalVariable variable : variables) locals.add(node("local:" + variable.name(), variable.name(),
                            values.get(variable), declared(variable.typeName(), variable.genericSignature()), Set.of(), 0,
                            (variable.isArgument() ? "Argument" : "Local variable") + generic(variable.genericSignature())));
                    } catch (AbsentInformationException absent) {
                        reply.put("locals_error", "Compile with javac -g to inspect local variables");
                    }
                    ReferenceType type = frame.location().declaringType();
                    long staticCount = type.allFields().stream().filter(Field::isStatic).count();
                    if (staticCount > 0) {
                        String key = "local:@static";
                        handles.put(key, new Handle(null, type.name(), Set.of(), 0, false, null, null, type, false));
                        locals.add(synthetic(key, "Static fields", type.name(), staticCount + " fields", "fields", true));
                    }
                    List<Object> watchNodes = new ArrayList<>();
                    for (String expression : watches) {
                        String key = "watch:" + expression;
                        try { watchNodes.add(node(key, expression, evaluate(expression), "", Set.of(), 0, "Watch expression")); }
                        catch (Exception error) { watchNodes.add(errorNode(key, expression, message(error))); }
                    }
                    reply.put("kind", "snapshot");
                    reply.put("locals", locals);
                    reply.put("watches", watchNodes);
                } else {
                    reply.put("kind", "children");
                    if (requestEpoch != epoch) throw new IllegalStateException("Stale inspection request");
                    if (start < 0) throw new IllegalArgumentException("Invalid inspection offset");
                    children(id, start, reply);
                }
            } catch (Exception error) {
                reply.put("kind", action == 1 ? "snapshot" : "children");
                reply.put("error", message(error));
            }
            byte[] bytes = json(reply).getBytes(java.nio.charset.StandardCharsets.UTF_8);
            out.writeInt(bytes.length); out.write(bytes); out.flush();
        }
    }

    private static String declared(String fallback, String signature) {
        if (signature == null) return fallback;
        try { return new Signature(signature).type(); } catch (RuntimeException ignored) { return fallback; }
    }
    private static String generic(String signature) {
        return signature == null ? "" : " · " + declared("", signature);
    }
    private static final class Signature {
        final String text; int at;
        Signature(String text) { this.text = text; }
        String type() {
            char token = text.charAt(at++);
            return switch (token) {
                case '[' -> type() + "[]";
                case '+' -> "? extends " + type();
                case '-' -> "? super " + type();
                case '*' -> "?";
                case 'T' -> { int end = text.indexOf(';', at); String name = text.substring(at, end); at = end + 1; yield name; }
                case 'L' -> {
                    StringBuilder name = new StringBuilder();
                    while (text.charAt(at) != ';') {
                        char c = text.charAt(at++);
                        if (c == '<') {
                            List<String> arguments = new ArrayList<>();
                            while (text.charAt(at) != '>') arguments.add(type());
                            at++; name.append('<').append(String.join(", ", arguments)).append('>');
                        } else name.append(c == '/' || c == '$' ? '.' : c);
                    }
                    at++; yield name.toString();
                }
                case 'B' -> "byte"; case 'C' -> "char"; case 'D' -> "double";
                case 'F' -> "float"; case 'I' -> "int"; case 'J' -> "long";
                case 'S' -> "short"; case 'Z' -> "boolean"; default -> throw new IllegalArgumentException();
            };
        }
    }
    private static String message(Exception error) {
        if (error instanceof IncompatibleThreadStateException) return "Thread is running";
        if (error instanceof ObjectCollectedException) return "Object is no longer available";
        return error.getMessage() == null ? error.getClass().getSimpleName() : error.getMessage();
    }
    private static String readString(DataInputStream in) throws IOException {
        int size = in.readInt();
        if (size < 0 || size > 1_048_576) throw new IOException("Invalid inspection string");
        byte[] bytes = in.readNBytes(size);
        if (bytes.length != size) throw new EOFException();
        return new String(bytes, java.nio.charset.StandardCharsets.UTF_8);
    }
    private static Map<String, Object> obj(Object... pairs) {
        Map<String, Object> result = new LinkedHashMap<>();
        for (int i = 0; i < pairs.length; i += 2) result.put((String)pairs[i], pairs[i + 1]);
        return result;
    }
    private static Map<String, Object> synthetic(String id, String name, String type, String summary, String kind, boolean expandable) {
        return obj("id", id, "name", name, "type_name", type, "declared_type", type,
            "summary", summary, "kind", kind, "expandable", expandable, "detail", "");
    }
    private static Map<String, Object> errorNode(String id, String name, String error) {
        return synthetic(id, name, "", error, "error", false);
    }

    private Map<String, Object> node(String id, String name, Value value, String declared,
                                   Set<Long> parents, int depth, String detail) {
        String type = value == null ? declared : value.type().name();
        String kind = "value", summary;
        boolean expandable = false;
        Long identity = null;
        Integer count = null;
        if (value == null) { kind = "null"; summary = "null"; }
        else if (value instanceof StringReference string) {
            kind = "string";
            identity = string.uniqueID();
            String text = string.value();
            summary = quote(text.length() > 400 ? text.substring(0, 400) + "…" : text);
            detail += " · " + text.length() + " characters";
        } else if (value instanceof PrimitiveValue) {
            summary = value.toString();
            kind = value instanceof BooleanValue ? "boolean" : value instanceof CharValue ? "string" : "number";
        } else if (value instanceof ClassObjectReference classObject) {
            summary = classObject.reflectedType().name() + ".class";
        } else {
            ObjectReference object = (ObjectReference)value;
            identity = object.uniqueID();
            if (parents.contains(identity)) {
                summary = "↩ " + simple(type) + " #" + identity;
                kind = "reference";
            } else if (depth >= 16 || handles.size() >= MAX_NODES) {
                summary = "Inspection depth/size limit"; kind = "reference";
            } else {
                Shape shape = shape(object, 0);
                kind = shape.kind;
                count = shape.count >= 0 ? shape.count : null;
                expandable = true;
                if (kind.equals("object")) {
                    Value boxed = isBoxed(type) ? field(object, "value") : null;
                    if (boxed instanceof PrimitiveValue) { summary = boxed.toString(); expandable = false; kind = "number"; }
                    else if (isA(object.referenceType(), "java.lang.Enum") && field(object, "name") instanceof StringReference enumName) {
                        summary = enumName.value();
                    } else summary = simple(type) + " #" + identity;
                } else if (kind.equals("optional")) summary = shape.count == 0 ? "empty" : "present";
                else summary = shape.count + (kind.startsWith("map") ? " entries" : " items");
                if (value instanceof ArrayReference array && array.length() == 0) expandable = false;
                if (expandable) {
                    Set<Long> ancestors = new HashSet<>(parents); ancestors.add(identity);
                    handles.put(id, Handle.value(value, declared, Set.copyOf(ancestors), depth));
                }
            }
        }
        Map<String, Object> result = synthetic(id, name, type, summary, kind, expandable);
        result.put("declared_type", declared);
        result.put("detail", detail);
        result.put("object_id", identity);
        result.put("count", count);
        return result;
    }
    private static boolean isBoxed(String type) {
        return Set.of("java.lang.Integer", "java.lang.Long", "java.lang.Short", "java.lang.Byte",
            "java.lang.Float", "java.lang.Double", "java.lang.Boolean", "java.lang.Character").contains(type);
    }
    private static String simple(String type) { return type.substring(type.lastIndexOf('.') + 1).replace('$', '.'); }
    private static Value field(ObjectReference object, String name) {
        Field field = object.referenceType().fieldByName(name);
        return field == null ? null : object.getValue(field);
    }
    private static int integer(Value value, int fallback) { return value instanceof IntegerValue i ? i.value() : fallback; }
    private static boolean isA(ReferenceType type, String name) {
        for (int i = 0; type != null && i < 32; i++) {
            if (type.name().equals(name)) return true;
            type = type instanceof ClassType c ? c.superclass() : null;
        }
        return false;
    }
    private Shape shape(ObjectReference object, int depth) {
        if (depth > 8) return new Shape("object", -1, object, null, 0, null);
        if (object instanceof ArrayReference array) return new Shape("array", array.length(), object, array, 0, null);
        ReferenceType type = object.referenceType();
        String name = type.name();
        if (isA(type, "java.util.ArrayList") && field(object, "elementData") instanceof ArrayReference array)
            return new Shape("list", integer(field(object, "size"), 0), object, array, 0, null);
        if (name.equals("java.util.Arrays$ArrayList") && field(object, "a") instanceof ArrayReference array)
            return new Shape("list", array.length(), object, array, 0, null);
        if ((name.contains("ImmutableCollections$ListN") && field(object, "elements") instanceof ArrayReference)
                || name.equals("java.util.concurrent.CopyOnWriteArrayList")) {
            ArrayReference array = (ArrayReference)field(object, name.contains("ListN") ? "elements" : "array");
            return new Shape("list", array.length(), object, array, 0, null);
        }
        if (name.contains("ImmutableCollections$List12")) {
            List<Value> values = new ArrayList<>(); values.add(field(object, "e0"));
            Value second = field(object, "e1");
            ReferenceType outer = vm.classesByName("java.util.ImmutableCollections").get(0);
            Value empty = outer.getValue(outer.fieldByName("EMPTY"));
            if (!Objects.equals(second, empty)) values.add(second);
            return new Shape("list", values.size(), object, null, 0, values);
        }
        if (isA(type, "java.util.LinkedList")) return new Shape("linked", integer(field(object, "size"), 0), object, null, 0, null);
        if (isA(type, "java.util.ArrayDeque") && field(object, "elements") instanceof ArrayReference array) {
            int head = integer(field(object, "head"), 0), tail = integer(field(object, "tail"), 0);
            return new Shape("list", (tail - head + array.length()) % array.length(), object, array, head, null);
        }
        if (isA(type, "java.util.HashMap") || isA(type, "java.util.TreeMap"))
            return new Shape("map", integer(field(object, "size"), 0), object, null, 0, null);
        if (name.contains("ImmutableCollections$Map1"))
            return new Shape("map-one", 1, object, null, 0, null);
        if (name.contains("ImmutableCollections$MapN"))
            return new Shape("map-array", integer(field(object, "size"), 0), object, (ArrayReference)field(object, "table"), 0, null);
        if (isA(type, "java.util.HashSet") && field(object, "map") instanceof ObjectReference map) {
            Shape shape = shape(map, depth + 1);
            return new Shape("set", shape.count, map, shape.array, 0, null);
        }
        if (name.equals("java.util.Optional")) {
            Value value = field(object, "value");
            List<Value> values = new ArrayList<>(); if (value != null) values.add(value);
            return new Shape("optional", values.size(), object, null, 0, values);
        }
        if (name.startsWith("java.util.Collections$")) {
            if (name.contains("EmptyList")) return new Shape("list", 0, object, null, 0, List.of());
            if (name.contains("SingletonList")) {
                List<Value> values = new ArrayList<>(); values.add(field(object, "element"));
                return new Shape("list", 1, object, null, 0, values);
            }
            for (String delegate : List.of("list", "c", "m")) {
                if (field(object, delegate) instanceof ObjectReference inner && inner.uniqueID() != object.uniqueID()) {
                    Shape shape = shape(inner, depth + 1);
                    if (!shape.kind.equals("object")) return shape;
                }
            }
        }
        return new Shape("object", -1, object, null, 0, null);
    }

    private void children(String id, int start, Map<String, Object> reply) throws Exception {
        Handle handle = handles.get(id);
        if (handle == null) throw new IllegalStateException("Value changed; refresh this frame");
        List<Object> nodes = new ArrayList<>();
        int total;
        if (handle.entry) {
            total = 2;
            if (start == 0) {
                nodes.add(node(id + "/key", "key", handle.mapKey, "", handle.ancestors, handle.depth + 1, "Map key"));
                nodes.add(node(id + "/value", "value", handle.mapValue, "", handle.ancestors, handle.depth + 1, "Map value"));
            }
        } else if (handle.statics != null) {
            List<Field> fields = handle.statics.allFields().stream().filter(Field::isStatic).toList();
            total = fields.size();
            List<Field> page = fields.subList(Math.min(start, total), Math.min(start + PAGE, total));
            addFields(id, handle, page, handle.statics.getValues(page), nodes);
        } else {
            ObjectReference object = (ObjectReference)handle.value;
            Shape shape = handle.fields ? new Shape("object", -1, object, null, 0, null) : shape(object, 0);
            if (shape.kind.equals("object")) {
                List<Field> fields = object.referenceType().allFields().stream().filter(f -> !f.isStatic()).toList();
                total = fields.size();
                List<Field> page = fields.subList(Math.min(start, total), Math.min(start + PAGE, total));
                addFields(id, handle, page, object.getValues(page), nodes);
            } else {
                total = shape.count;
                int end = Math.min(start + PAGE, total);
                if (shape.kind.equals("linked")) {
                    ObjectReference cursor = (ObjectReference)field(shape.object, "first");
                    if (end > 1024) throw new IllegalArgumentException("Linked-list inspection is limited to 1024 items");
                    for (int i = 0; cursor != null && i < end; i++) {
                        if (i >= start) nodes.add(node(id + "/" + i, "[" + i + "]", field(cursor, "item"), "", handle.ancestors, handle.depth + 1, "List element"));
                        cursor = (ObjectReference)field(cursor, "next");
                    }
                } else if (shape.kind.startsWith("map") || shape.kind.equals("set")) {
                    List<Value[]> entries;
                    try { entries = mapEntries(shape, end); }
                    catch (IllegalArgumentException tooLarge) {
                        nodes.add(errorNode(id + "/limit", "Logical view", tooLarge.getMessage()));
                        entries = List.of(); total = 0;
                    }
                    for (int i = start; i < Math.min(end, entries.size()); i++) {
                        Value[] pair = entries.get(i);
                        if (shape.kind.equals("set")) nodes.add(node(id + "/" + i, "[" + i + "]", pair[0], "", handle.ancestors, handle.depth + 1, "Set element"));
                        else {
                            String key = id + "/entry:" + i;
                            // A synthetic entry also supports null keys and values.
                            handles.put(key, new Handle(null, "", handle.ancestors, handle.depth + 1, true, pair[0], pair[1], null, false));
                            Map<String, Object> entry = synthetic(key, "[" + i + "]", "Map.Entry", concise(pair[0]) + " → " + concise(pair[1]), "entry", true);
                            nodes.add(entry);
                        }
                    }
                } else if (shape.array != null) {
                    List<Value> page = shape.head == 0 ? shape.array.getValues(Math.min(start, shape.array.length()), Math.max(0, end - start)) : null;
                    for (int i = start; i < end; i++) {
                        int index = shape.kind.equals("array") ? i : (shape.head + i) % shape.array.length();
                        nodes.add(node(id + "/" + i, "[" + i + "]", page == null ? shape.array.getValue(index) : page.get(i - start),
                            ((ArrayType)shape.array.referenceType()).componentTypeName(), handle.ancestors, handle.depth + 1, "Element " + i));
                    }
                } else if (shape.inline != null) {
                    for (int i = start; i < end; i++) nodes.add(node(id + "/" + i,
                        shape.kind.equals("optional") ? "value" : "[" + i + "]", shape.inline.get(i), "", handle.ancestors, handle.depth + 1, "Collection element"));
                }
                if (!(object instanceof ArrayReference) && start == 0) {
                    String fieldsId = id + "/@fields";
                    handles.put(fieldsId, new Handle(object, handle.declared, handle.ancestors, handle.depth, false, null, null, null, true));
                    nodes.add(synthetic(fieldsId, "Fields", object.referenceType().name(), "", "fields", true));
                }
            }
        }
        reply.put("nodes", nodes);
        reply.put("total", total);
        reply.put("next", Math.min(start + PAGE, total));
    }
    private void addFields(String id, Handle parent, List<Field> fields, Map<Field, Value> values, List<Object> nodes) {
        for (Field field : fields) {
            String key = id + "/field:" + field.declaringType().name() + "." + field.name();
            String modifiers = (field.isPrivate() ? "private " : field.isProtected() ? "protected " : field.isPublic() ? "public " : "")
                + (field.isStatic() ? "static " : "") + (field.isFinal() ? "final " : "");
            nodes.add(node(key, field.name(), values.get(field), declared(field.typeName(), field.genericSignature()), parent.ancestors,
                parent.depth + 1, modifiers + field.declaringType().name() + generic(field.genericSignature())));
        }
    }
    private List<Value[]> mapEntries(Shape shape, int limit) {
        List<Value[]> result = new ArrayList<>();
        if (shape.kind.equals("map-one")) { result.add(new Value[]{field(shape.object, "k0"), field(shape.object, "v0")}); return result; }
        if (shape.kind.equals("map-array")) {
            for (int i = 0; i < shape.array.length() && result.size() < limit; i += 2) {
                Value key = shape.array.getValue(i);
                if (key != null) result.add(new Value[]{key, shape.array.getValue(i + 1)});
            }
            return result;
        }
        ObjectReference object = shape.object;
        if (isA(object.referenceType(), "java.util.LinkedHashMap")) {
            ObjectReference cursor = (ObjectReference)field(object, "head");
            while (cursor != null && result.size() < limit) {
                result.add(new Value[]{field(cursor, "key"), field(cursor, "value")});
                cursor = (ObjectReference)field(cursor, "after");
            }
        } else if (isA(object.referenceType(), "java.util.TreeMap")) {
            Deque<ObjectReference> stack = new ArrayDeque<>();
            ObjectReference cursor = (ObjectReference)field(object, "root");
            while ((cursor != null || !stack.isEmpty()) && result.size() < limit) {
                while (cursor != null) { stack.push(cursor); cursor = (ObjectReference)field(cursor, "left"); }
                cursor = stack.pop(); result.add(new Value[]{field(cursor, "key"), field(cursor, "value")});
                cursor = (ObjectReference)field(cursor, "right");
            }
        } else if (field(object, "table") instanceof ArrayReference table) {
            for (int start = 0; start < table.length() && result.size() < limit; start += 64) {
                if (start >= 8192) throw new IllegalArgumentException("Map scan limit reached; expand Fields instead");
                for (Value bucket : table.getValues(start, Math.min(64, table.length() - start))) {
                    ObjectReference cursor = (ObjectReference)bucket;
                    while (cursor != null && result.size() < limit) {
                        result.add(new Value[]{field(cursor, "key"), field(cursor, "value")});
                        cursor = (ObjectReference)field(cursor, "next");
                    }
                    if (result.size() >= limit) break;
                }
            }
        }
        return result;
    }
    private String concise(Value value) {
        if (value == null) return "null";
        if (value instanceof StringReference string) {
            String text = string.value(); return quote(text.length() > 60 ? text.substring(0, 60) + "…" : text);
        }
        if (value instanceof PrimitiveValue) return value.toString();
        ObjectReference object = (ObjectReference)value;
        if (isBoxed(object.referenceType().name())) return String.valueOf(field(object, "value"));
        return simple(object.referenceType().name()) + " #" + object.uniqueID();
    }

    /** Read-only watch paths: locals, this, instance/static fields and literal array indexes. */
    private Value evaluate(String expression) throws Exception {
        String text = expression.trim();
        String identifier = "[\\p{javaJavaIdentifierStart}][\\p{javaJavaIdentifierPart}]*";
        String indexes = "(?:\\s*\\[\\s*[0-9]+\\s*\\])*";
        if (!text.matches(identifier + indexes + "(?:\\s*\\.\\s*" + identifier + indexes + ")*"))
            throw new IllegalArgumentException("Use a local, field path, or array index; use the console for method calls");
        String[] parts = text.split("\\.");
        String root = parts[0].split("\\[")[0].trim();
        Value current;
        if (root.equals("this")) current = frame.thisObject();
        else {
            LocalVariable variable;
            try { variable = frame.visibleVariableByName(root); } catch (AbsentInformationException unavailable) { variable = null; }
            if (variable != null) current = frame.getValue(variable);
            else {
                ObjectReference self = frame.thisObject();
                Field field = frame.location().declaringType().fieldByName(root);
                if (field == null) throw new IllegalArgumentException("Not available in this frame: " + root);
                current = field.isStatic() ? frame.location().declaringType().getValue(field) : self.getValue(field);
            }
        }
        for (int i = 0; i < parts.length; i++) {
            String part = parts[i].trim();
            int bracket = part.indexOf('[');
            String name = bracket < 0 ? part : part.substring(0, bracket).trim();
            if (i > 0) {
                if (current == null) throw new IllegalArgumentException("Null while reading " + name);
                if (current instanceof ArrayReference array && name.equals("length")) current = vm.mirrorOf(array.length());
                else if (current instanceof ObjectReference object) {
                    Field field = object.referenceType().fieldByName(name);
                    if (field == null) throw new IllegalArgumentException("No field named " + name);
                    current = object.getValue(field);
                } else throw new IllegalArgumentException("Not an object: " + name);
            }
            while (bracket >= 0) {
                int end = part.indexOf(']', bracket);
                if (end < 0) throw new IllegalArgumentException("Invalid index");
                int index = Integer.parseInt(part.substring(bracket + 1, end).trim());
                if (current instanceof ArrayReference array) current = array.getValue(index);
                else if (current instanceof ObjectReference object) {
                    Shape shape = shape(object, 0);
                    if (index < 0 || index >= shape.count) throw new IllegalArgumentException("Index out of bounds: " + index);
                    if (shape.array != null && !shape.kind.startsWith("map")) current = shape.array.getValue((shape.head + index) % shape.array.length());
                    else if (shape.inline != null) current = shape.inline.get(index);
                    else if (shape.kind.equals("linked") && index < 1024) {
                        ObjectReference cursor = (ObjectReference)field(object, "first");
                        for (int n = 0; n < index; n++) cursor = (ObjectReference)field(cursor, "next");
                        current = field(cursor, "item");
                    } else throw new IllegalArgumentException("This value does not support indexed inspection");
                } else throw new IllegalArgumentException("Not an indexed value");
                bracket = part.indexOf('[', end + 1);
            }
        }
        return current;
    }
    private static String quote(String text) {
        StringBuilder out = new StringBuilder("\"");
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\""); case '\\' -> out.append("\\\\");
                case '\n' -> out.append("\\n"); case '\r' -> out.append("\\r"); case '\t' -> out.append("\\t");
                default -> {
                    if (c < 32) out.append(String.format("\\u%04x", (int)c));
                    else if (Character.isHighSurrogate(c) && i + 1 < text.length() && Character.isLowSurrogate(text.charAt(i + 1))) {
                        out.append(c).append(text.charAt(++i));
                    } else if (Character.isSurrogate(c)) out.append('\ufffd');
                    else out.append(c);
                }
            }
        }
        return out.append('"').toString();
    }
    private static String json(Object value) {
        if (value == null) return "null";
        if (value instanceof String string) return quote(string);
        if (value instanceof Number || value instanceof Boolean) return value.toString();
        if (value instanceof Map<?, ?> map) {
            List<String> entries = new ArrayList<>();
            for (var entry : map.entrySet()) entries.add(quote((String)entry.getKey()) + ":" + json(entry.getValue()));
            return "{" + String.join(",", entries) + "}";
        }
        if (value instanceof List<?> list) return "[" + String.join(",", list.stream().map(JfInspector::json).toList()) + "]";
        throw new IllegalArgumentException("Unsupported inspection value");
    }
}
