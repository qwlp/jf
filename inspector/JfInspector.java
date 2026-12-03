import com.sun.jdi.*;
import java.io.*;
import java.util.*;
import java.util.regex.Pattern;

/** Structured, read-only inspection on the debugger-owned JDI connection. */
public final class JfInspector {
    private final Map<String, Handle> handles = new HashMap<>();
    private final Map<Long, ObjectReference> vizObjects = new HashMap<>();
    private final Map<ReferenceType, Map<String, Field>> fieldCache = new HashMap<>();
    private Value immutableEmpty;
    private boolean immutableEmptyLoaded;
    private long epoch;
    StackFrame frame;
    volatile VirtualMachine vm;
    private static final int PAGE = 32;
    private static final int MAX_NODES = 8192;
    private static final Set<String> BOXED_TYPES = Set.of(
        "java.lang.Integer", "java.lang.Long", "java.lang.Short", "java.lang.Byte",
        "java.lang.Float", "java.lang.Double", "java.lang.Boolean", "java.lang.Character"
    );
    private static final List<String> DELEGATE_FIELDS = List.of("list", "c", "m");
    private static final List<String> LR_SLOTS = List.of("left", "right");
    private static final List<String> WRAPPER_FIELDS = List.of("root", "head", "first", "top");
    private static final List<String> PEEK_PREFERRED = List.of("id", "key", "val", "value", "name", "title", "label", "code");
    private static final List<String> LABEL_PREFERRED = List.of("val", "value", "key", "data", "item", "name", "title", "label", "id");
    private static final List<String> PAYLOAD_FIELDS = List.of("data", "item", "val", "value", "key", "element", "entry", "payload");
    private static final Pattern EVAL_PATTERN = Pattern.compile(
        "[\\p{javaJavaIdentifierStart}][\\p{javaJavaIdentifierPart}]*(?:\\s*\\[\\s*[0-9]+\\s*\\])*(?:\\s*\\.\\s*[\\p{javaJavaIdentifierStart}][\\p{javaJavaIdentifierPart}]*(?:\\s*\\[\\s*[0-9]+\\s*\\])*)*"
    );

    private record Handle(Value value, String declared, Set<Long> ancestors, int depth,
                          boolean entry, Value mapKey,
                          Value mapValue, ReferenceType statics, boolean fields) {
        static Handle value(Value value, String declared, Set<Long> parents, int depth) {
            return new Handle(value, declared, parents, depth, false, null, null, null, false);
        }
    }
    private record Shape(String kind, int count, ObjectReference object, ArrayReference array,
                         int head, List<Value> inline) {}

    void serve(InputStream input, OutputStream output) throws IOException {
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
            synchronized (this) {
                try {
                    if (action == 1) {
                        epoch = requestEpoch;
                        handles.clear();
                        vizObjects.clear();
                        if (vm == null) throw new IllegalStateException("No connected Java target");
                        List<ThreadReference> threads = vm.allThreads().stream()
                            .filter(t -> (Long.toString(t.uniqueID()).equals(thread) || t.name().equals(thread)) && t.isSuspended()).toList();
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
                    } else if (action == 3) {
                        reply.put("kind", "visualize");
                        if (requestEpoch != epoch) throw new IllegalStateException("Stale inspection request");
                        visualize(id, start, watches, reply);
                    } else {
                        reply.put("kind", "children");
                        if (requestEpoch != epoch) throw new IllegalStateException("Stale inspection request");
                        if (start < 0) throw new IllegalArgumentException("Invalid inspection offset");
                        children(id, start, reply);
                    }
                } catch (Exception error) {
                    reply.put("kind", action == 1 ? "snapshot" : action == 3 ? "visualize" : "children");
                    reply.put("error", message(error));
                }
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
        return signature == null ? "" : " (" + declared("", signature) + ")";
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
    static Map<String, Object> obj(Object... pairs) {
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
            detail += " (" + text.length() + " characters)";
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
        return BOXED_TYPES.contains(type);
    }
    private static String simple(String type) { return type.substring(type.lastIndexOf('.') + 1).replace('$', '.'); }
    private Field cachedField(ReferenceType type, String name) {
        Map<String, Field> map = fieldCache.computeIfAbsent(type, ignored -> new HashMap<>());
        if (map.containsKey(name)) return map.get(name);
        Field f = type.fieldByName(name);
        map.put(name, f);
        return f;
    }
    private Value field(ObjectReference object, String name) {
        Field field = cachedField(object.referenceType(), name);
        return field == null ? null : object.getValue(field);
    }
    private Value[] fields(ObjectReference object, String... names) {
        ReferenceType type = object.referenceType();
        List<Field> toFetch = new ArrayList<>(names.length);
        Field[] resolved = new Field[names.length];
        for (int i = 0; i < names.length; i++) {
            Field f = cachedField(type, names[i]);
            resolved[i] = f;
            if (f != null) toFetch.add(f);
        }
        Value[] out = new Value[names.length];
        if (toFetch.isEmpty()) return out;
        Map<Field, Value> vals = object.getValues(toFetch);
        for (int i = 0; i < names.length; i++) {
            if (resolved[i] != null) out[i] = vals.get(resolved[i]);
        }
        return out;
    }
    private Value getImmutableEmpty() {
        if (!immutableEmptyLoaded) {
            immutableEmptyLoaded = true;
            List<ReferenceType> classes = vm.classesByName("java.util.ImmutableCollections");
            if (!classes.isEmpty()) {
                ReferenceType outer = classes.get(0);
                Field f = cachedField(outer, "EMPTY");
                if (f != null) immutableEmpty = outer.getValue(f);
            }
        }
        return immutableEmpty;
    }
    private static List<Value> readRingSlice(ArrayReference array, int head, int start, int count) {
        int len = array.length();
        if (len == 0 || count <= 0) return List.of();
        int n = Math.min(count, len);
        int firstStart = (head + start) % len;
        int firstLen = Math.min(n, len - firstStart);
        List<Value> first = array.getValues(firstStart, firstLen);
        if (firstLen == n) return first;
        List<Value> combined = new ArrayList<>(n);
        combined.addAll(first);
        combined.addAll(array.getValues(0, n - firstLen));
        return combined;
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
        if (isA(type, "java.util.ArrayList")) {
            Value[] fv = fields(object, "elementData", "size");
            if (fv[0] instanceof ArrayReference array)
                return new Shape("list", integer(fv[1], 0), object, array, 0, null);
        }
        if (name.equals("java.util.Arrays$ArrayList") && field(object, "a") instanceof ArrayReference array)
            return new Shape("list", array.length(), object, array, 0, null);
        if (name.contains("ImmutableCollections$ListN")) {
            if (field(object, "elements") instanceof ArrayReference array)
                return new Shape("list", array.length(), object, array, 0, null);
        }
        if (name.equals("java.util.concurrent.CopyOnWriteArrayList")) {
            if (field(object, "array") instanceof ArrayReference array)
                return new Shape("list", array.length(), object, array, 0, null);
        }
        if (name.contains("ImmutableCollections$List12")) {
            Value[] fv = fields(object, "e0", "e1");
            List<Value> values = new ArrayList<>(2); values.add(fv[0]);
            if (!Objects.equals(fv[1], getImmutableEmpty())) values.add(fv[1]);
            return new Shape("list", values.size(), object, null, 0, values);
        }
        if (isA(type, "java.util.LinkedList")) return new Shape("linked", integer(field(object, "size"), 0), object, null, 0, null);
        if (isA(type, "java.util.ArrayDeque")) {
            Value[] fv = fields(object, "elements", "head", "tail");
            if (fv[0] instanceof ArrayReference array && array.length() > 0) {
                int head = integer(fv[1], 0), tail = integer(fv[2], 0);
                return new Shape("list", (tail - head + array.length()) % array.length(), object, array, head, null);
            }
        }
        if (isA(type, "java.util.HashMap") || isA(type, "java.util.TreeMap"))
            return new Shape("map", integer(field(object, "size"), 0), object, null, 0, null);
        if (name.contains("ImmutableCollections$Map1"))
            return new Shape("map-one", 1, object, null, 0, null);
        if (name.contains("ImmutableCollections$MapN")) {
            Value[] fv = fields(object, "size", "table");
            return new Shape("map-array", integer(fv[0], 0), object, (ArrayReference)fv[1], 0, null);
        }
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
            for (String delegate : DELEGATE_FIELDS) {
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
        if (handle == null && id.startsWith("obj:")) {
            try {
                long oid = Long.parseLong(id.substring(4));
                ObjectReference ref = vizObjects.get(oid);
                if (ref != null) {
                    handle = Handle.value(ref, ref.referenceType().name(), Set.of(oid), 0);
                    handles.put(id, handle);
                }
            } catch (NumberFormatException ignored) {}
        }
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
                        if (i >= start) {
                            Value[] fv = fields(cursor, "item", "next");
                            nodes.add(node(id + "/" + i, "[" + i + "]", fv[0], "", handle.ancestors, handle.depth + 1, "List element"));
                            cursor = (ObjectReference)fv[1];
                        } else {
                            cursor = (ObjectReference)field(cursor, "next");
                        }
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
                    int pageLen = Math.max(0, end - start);
                    List<Value> page = shape.kind.equals("array")
                        ? (pageLen > 0 ? shape.array.getValues(Math.min(start, shape.array.length()), Math.min(pageLen, Math.max(0, shape.array.length() - start))) : List.of())
                        : readRingSlice(shape.array, shape.head, start, pageLen);
                    String compType = ((ArrayType)shape.array.referenceType()).componentTypeName();
                    for (int i = 0; i < page.size(); i++) {
                        nodes.add(node(id + "/" + (start + i), "[" + (start + i) + "]", page.get(i),
                            compType, handle.ancestors, handle.depth + 1, "Element " + (start + i)));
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
        if (shape.kind.equals("map-one")) {
            Value[] fv = fields(shape.object, "k0", "v0");
            result.add(new Value[]{fv[0], fv[1]});
            return result;
        }
        if (shape.kind.equals("map-array")) {
            int len = shape.array.length();
            for (int start = 0; start < len && result.size() < limit; start += 64) {
                List<Value> chunk = shape.array.getValues(start, Math.min(64, len - start));
                for (int i = 0; i + 1 < chunk.size() && result.size() < limit; i += 2) {
                    Value key = chunk.get(i);
                    if (key != null) result.add(new Value[]{key, chunk.get(i + 1)});
                }
            }
            return result;
        }
        ObjectReference object = shape.object;
        if (isA(object.referenceType(), "java.util.LinkedHashMap")) {
            ObjectReference cursor = (ObjectReference)field(object, "head");
            while (cursor != null && result.size() < limit) {
                Value[] fv = fields(cursor, "key", "value", "after");
                result.add(new Value[]{fv[0], fv[1]});
                cursor = (ObjectReference)fv[2];
            }
        } else if (isA(object.referenceType(), "java.util.TreeMap")) {
            Deque<ObjectReference> stack = new ArrayDeque<>();
            ObjectReference cursor = (ObjectReference)field(object, "root");
            while ((cursor != null || !stack.isEmpty()) && result.size() < limit) {
                while (cursor != null) { stack.push(cursor); cursor = (ObjectReference)field(cursor, "left"); }
                cursor = stack.pop();
                Value[] fv = fields(cursor, "key", "value", "right");
                result.add(new Value[]{fv[0], fv[1]});
                cursor = (ObjectReference)fv[2];
            }
        } else if (field(object, "table") instanceof ArrayReference table) {
            for (int start = 0; start < table.length() && result.size() < limit; start += 64) {
                if (start >= 8192) throw new IllegalArgumentException("Map scan limit reached; expand Fields instead");
                for (Value bucket : table.getValues(start, Math.min(64, table.length() - start))) {
                    ObjectReference cursor = (ObjectReference)bucket;
                    while (cursor != null && result.size() < limit) {
                        Value[] fv = fields(cursor, "key", "value", "next");
                        result.add(new Value[]{fv[0], fv[1]});
                        cursor = (ObjectReference)fv[2];
                    }
                    if (result.size() >= limit) break;
                }
            }
        }
        return result;
    }
    private void visualize(String id, int maxNodesRaw, List<String> options, Map<String, Object> reply) throws Exception {
        int maxNodes = Math.max(8, Math.min(512, maxNodesRaw <= 0 ? 128 : maxNodesRaw));
        String modeOverride = options.size() > 0 ? options.get(0).trim().toLowerCase(Locale.ROOT) : "auto";
        String labelOverride = options.size() > 1 ? options.get(1).trim() : "";
        String edgesOverride = options.size() > 2 ? options.get(2).trim() : "";

        Value target = resolveTarget(id);
        String rootName = displayName(id);
        reply.put("root_name", rootName);
        reply.put("frame_ints", List.of());

        if (target == null) {
            reply.put("root_type", "null");
            reply.put("detected_view", "empty");
            reply.put("active_view", "empty");
            reply.put("available_views", List.of());
            reply.put("error", "Value is null");
            return;
        }
        if (target instanceof PrimitiveValue || target instanceof StringReference || target instanceof ClassObjectReference) {
            String summary = concise(target);
            String typeName = target.type().name();
            reply.put("root_type", typeName);
            reply.put("detected_view", "sequence");
            reply.put("active_view", "sequence");
            reply.put("available_views", List.of("sequence"));
            List<Object> items = List.of(obj(
                "index", 0, "value", summary, "type_name", typeName,
                "kind", target instanceof StringReference ? "string" : "number", "object_id", null
            ));
            reply.put("sequence", obj("items", items, "total", 1, "truncated", false));
            return;
        }

        ObjectReference object = (ObjectReference)target;
        vizObjects.put(object.uniqueID(), object);
        ReferenceType refType = object.referenceType();
        String typeName = refType.name();
        reply.put("root_type", typeName);
        reply.put("root_object_id", object.uniqueID());

        Shape shape = shape(object, 0);
        boolean isPriorityQueue = isA(refType, "java.util.PriorityQueue") && field(object, "queue") instanceof ArrayReference;
        boolean isTreeMap = isA(refType, "java.util.TreeMap");
        boolean isHashMap = isA(refType, "java.util.HashMap") || isA(refType, "java.util.concurrent.ConcurrentHashMap");

        String detected;
        List<String> available = new ArrayList<>();
        if (isPriorityQueue) {
            detected = "tree";
            available.add("tree");
            available.add("sequence");
        } else if (isTreeMap) {
            detected = "tree";
            available.add("tree");
            available.add("table");
        } else if (isHashMap) {
            detected = "table";
            available.add("table");
            available.add("buckets");
        } else if (shape.kind.startsWith("map")) {
            detected = "table";
            available.add("table");
        } else if (shape.kind.equals("linked")) {
            detected = "linked";
            available.add("linked");
            available.add("sequence");
        } else if (!shape.kind.equals("object")) {
            detected = "sequence";
            available.add("sequence");
        } else {
            detected = detectCustomKind(object);
            if (detected.equals("tree")) {
                available.add("tree");
                available.add("graph");
            } else if (detected.equals("linked")) {
                available.add("linked");
                available.add("graph");
            } else {
                available.add("graph");
                available.add("tree");
            }
        }

        String active = (modeOverride.isEmpty() || modeOverride.equals("auto") || !available.contains(modeOverride))
            ? detected : modeOverride;
        reply.put("detected_view", detected);
        reply.put("active_view", active);
        reply.put("available_views", available);

        if (active.equals("sequence")) {
            reply.put("frame_ints", collectFrameInts());
            if (isPriorityQueue) {
                ArrayReference queue = (ArrayReference)field(object, "queue");
                int size = Math.min(integer(field(object, "size"), 0), queue.length());
                reply.put("sequence", buildArraySequence(queue, 0, size, maxNodes));
            } else if (shape.kind.equals("linked")) {
                reply.put("sequence", buildLinkedSequence(object, shape.count, maxNodes));
            } else if (shape.kind.equals("set")) {
                List<Value[]> entries = mapEntries(shape, Math.min(shape.count, maxNodes));
                List<Object> items = new ArrayList<>();
                for (int i = 0; i < entries.size(); i++) items.add(seqItem(i, entries.get(i)[0]));
                reply.put("sequence", obj("items", items, "total", shape.count, "truncated", shape.count > items.size()));
            } else if (shape.array != null) {
                reply.put("sequence", buildArraySequence(shape.array, shape.head, shape.count, maxNodes));
            } else if (shape.inline != null) {
                List<Object> items = new ArrayList<>();
                int limit = Math.min(shape.inline.size(), maxNodes);
                for (int i = 0; i < limit; i++) items.add(seqItem(i, shape.inline.get(i)));
                reply.put("sequence", obj("items", items, "total", shape.inline.size(), "truncated", shape.inline.size() > limit));
            }
        } else if (active.equals("table")) {
            List<Value[]> entries = mapEntries(shape, maxNodes);
            List<Object> rows = new ArrayList<>();
            for (int i = 0; i < entries.size(); i++) {
                Value k = entries.get(i)[0], v = entries.get(i)[1];
                rows.add(obj(
                    "index", i,
                    "key", concise(k),
                    "value", concise(v),
                    "key_type", k == null ? "null" : simple(k.type().name()),
                    "value_type", v == null ? "null" : simple(v.type().name()),
                    "key_id", k instanceof ObjectReference o ? o.uniqueID() : null,
                    "value_id", v instanceof ObjectReference o ? o.uniqueID() : null
                ));
            }
            reply.put("table", obj("entries", rows, "total", shape.count, "truncated", shape.count > rows.size()));
        } else if (active.equals("buckets")) {
            reply.put("buckets", buildHashBuckets(object, shape.count, maxNodes));
        } else if (active.equals("tree") && isPriorityQueue) {
            reply.put("graph", buildHeapGraph(object, maxNodes));
        } else if (active.equals("tree") && isTreeMap) {
            reply.put("graph", buildTreeMapGraph(object, maxNodes));
        } else if (active.equals("linked") && shape.kind.equals("linked")) {
            reply.put("graph", buildJdkLinkedListGraph(object, maxNodes));
        } else {
            reply.put("graph", buildObjectGraph(object, active, maxNodes, labelOverride, edgesOverride));
        }
    }

    private Value resolveTarget(String id) throws Exception {
        if (id.startsWith("obj:")) {
            long oid = Long.parseLong(id.substring(4));
            ObjectReference ref = vizObjects.get(oid);
            if (ref == null) throw new IllegalStateException("Object #" + oid + " is no longer cached; refresh view");
            return ref;
        }
        Handle handle = handles.get(id);
        if (handle != null && handle.value != null) return handle.value;
        String expr = id;
        if (expr.startsWith("local:")) expr = expr.substring(6);
        else if (expr.startsWith("watch:")) expr = expr.substring(6);
        return evaluate(expr);
    }

    private static String displayName(String id) {
        if (id.startsWith("local:")) return id.substring(6);
        if (id.startsWith("watch:")) return id.substring(6);
        return id;
    }

    private List<Object> collectFrameInts() {
        List<Object> ints = new ArrayList<>();
        if (frame == null) return ints;
        try {
            List<LocalVariable> vars = frame.visibleVariables();
            Map<LocalVariable, Value> vals = frame.getValues(vars);
            for (LocalVariable v : vars) {
                Value val = vals.get(v);
                Long num = null;
                if (val instanceof IntegerValue iv) num = (long)iv.value();
                else if (val instanceof ShortValue sv) num = (long)sv.value();
                else if (val instanceof ByteValue bv) num = (long)bv.value();
                else if (val instanceof LongValue lv) num = lv.value();
                else if (val instanceof ObjectReference o && o.referenceType().name().equals("java.lang.Integer")) {
                    if (field(o, "value") instanceof IntegerValue iv) num = (long)iv.value();
                }
                if (num != null && num >= -1 && num <= 1_000_000) {
                    ints.add(obj("name", v.name(), "value", num));
                }
            }
        } catch (Exception ignored) {}
        return ints;
    }

    private Map<String, Object> seqItem(int index, Value v) {
        Long oid = null;
        if (v instanceof ObjectReference o) {
            oid = o.uniqueID();
            vizObjects.put(oid, o);
        }
        String kind = v == null ? "null"
            : v instanceof StringReference ? "string"
            : v instanceof BooleanValue ? "boolean"
            : v instanceof PrimitiveValue ? "number"
            : "object";
        return obj(
            "index", index,
            "value", concise(v),
            "type_name", v == null ? "null" : simple(v.type().name()),
            "kind", kind,
            "object_id", oid
        );
    }

    private Map<String, Object> buildArraySequence(ArrayReference array, int head, int total, int maxNodes) {
        int count = Math.max(0, Math.min(total, maxNodes));
        List<Object> items = new ArrayList<>(count);
        if (count > 0 && array.length() > 0) {
            List<Value> vals = readRingSlice(array, head, 0, count);
            for (int i = 0; i < vals.size(); i++) items.add(seqItem(i, vals.get(i)));
        }
        return obj("items", items, "total", total, "truncated", total > items.size());
    }

    private Map<String, Object> buildLinkedSequence(ObjectReference list, int total, int maxNodes) {
        List<Object> items = new ArrayList<>();
        ObjectReference cursor = (ObjectReference)field(list, "first");
        Set<Long> seen = new HashSet<>();
        int i = 0;
        while (cursor != null && i < maxNodes && seen.add(cursor.uniqueID())) {
            Value[] fv = fields(cursor, "item", "next");
            items.add(seqItem(i++, fv[0]));
            cursor = (ObjectReference)fv[1];
        }
        return obj("items", items, "total", total, "truncated", total > items.size());
    }

    private Map<String, Object> buildHashBuckets(ObjectReference map, int size, int maxNodes) {
        Value tableVal = field(map, "table");
        if (!(tableVal instanceof ArrayReference table)) {
            return obj("capacity", 0, "size", size, "non_empty", 0, "max_chain", 0, "treeified", 0, "buckets", List.of(), "truncated", false);
        }
        int capacity = table.length();
        int nonEmpty = 0, maxChain = 0, treeifiedCount = 0, collected = 0;
        boolean truncated = false;
        List<Object> buckets = new ArrayList<>();
        int scanCap = Math.min(capacity, 4096);
        for (int start = 0; start < scanCap; start += 64) {
            List<Value> slice = table.getValues(start, Math.min(64, scanCap - start));
            for (int i = 0; i < slice.size(); i++) {
                Value headVal = slice.get(i);
                if (!(headVal instanceof ObjectReference head)) continue;
                nonEmpty++;
                boolean isTreeBin = head.referenceType().name().contains("TreeNode") || head.referenceType().name().contains("TreeBin");
                if (isTreeBin) treeifiedCount++;
                List<Object> chain = new ArrayList<>();
                ObjectReference cursor = head;
                if (head.referenceType().name().contains("TreeBin") && field(head, "first") instanceof ObjectReference first) {
                    cursor = first;
                }
                Set<Long> seen = new HashSet<>();
                while (cursor != null && seen.add(cursor.uniqueID())) {
                    if (collected >= maxNodes) { truncated = true; break; }
                    vizObjects.put(cursor.uniqueID(), cursor);
                    Value[] fv = fields(cursor, "key", "value", "val", "hash", "next");
                    Value k = fv[0];
                    Value v = fv[1] != null ? fv[1] : fv[2];
                    int hash = integer(fv[3], 0);
                    chain.add(obj(
                        "key", concise(k),
                        "value", concise(v),
                        "hash", hash,
                        "object_id", cursor.uniqueID()
                    ));
                    collected++;
                    cursor = fv[4] instanceof ObjectReference o ? o : null;
                }
                if (chain.size() > maxChain) maxChain = chain.size();
                if (!chain.isEmpty()) {
                    buckets.add(obj("index", start + i, "treeified", isTreeBin, "entries", chain));
                }
            }
        }
        return obj(
            "capacity", capacity,
            "size", size,
            "non_empty", nonEmpty,
            "max_chain", maxChain,
            "treeified", treeifiedCount,
            "buckets", buckets,
            "truncated", truncated || capacity > scanCap
        );
    }

    private Map<String, Object> buildHeapGraph(ObjectReference pq, int maxNodes) {
        Value[] fv = fields(pq, "queue", "size");
        ArrayReference queue = (ArrayReference)fv[0];
        int totalSize = integer(fv[1], 0);
        int size = Math.min(totalSize, Math.min(queue.length(), maxNodes));
        List<Object> nodes = new ArrayList<>(size);
        List<Object> edges = new ArrayList<>();
        if (size > 0) {
            List<Value> vals = queue.getValues(0, size);
            for (int i = 0; i < vals.size(); i++) {
                Value v = vals.get(i);
                long nid = i + 1L;
                String vText = concise(v);
                String vType = v == null ? "null" : simple(v.type().name());
                nodes.add(obj(
                    "object_id", nid,
                    "label", vText,
                    "sublabel", "[" + i + "]",
                    "type_name", vType,
                    "color", "",
                    "fields", List.of(
                        obj("name", "index", "value", String.valueOf(i), "type_name", "int", "kind", "number"),
                        obj("name", "value", "value", vText, "type_name", vType, "kind", "value")
                    )
                ));
                int left = 2 * i + 1, right = 2 * i + 2;
                if (left < size) edges.add(obj("from", nid, "to", left + 1L, "label", "L", "slot", "left", "back_edge", false));
                if (right < size) edges.add(obj("from", nid, "to", right + 1L, "label", "R", "slot", "right", "back_edge", false));
            }
        }
        return obj("layout", "tree", "root_id", size > 0 ? 1L : null, "nodes", nodes, "edges", edges, "truncated", totalSize > size);
    }

    private Map<String, Object> buildTreeMapGraph(ObjectReference map, int maxNodes) {
        Value rootVal = field(map, "root");
        if (!(rootVal instanceof ObjectReference root)) {
            return obj("layout", "tree", "root_id", null, "nodes", List.of(), "edges", List.of(), "truncated", false);
        }
        List<Object> nodes = new ArrayList<>();
        List<Object> edges = new ArrayList<>();
        Set<Long> visited = new HashSet<>();
        Deque<ObjectReference> queue = new ArrayDeque<>();
        visited.add(root.uniqueID());
        queue.add(root);
        boolean truncated = false;
        while (!queue.isEmpty()) {
            ObjectReference cur = queue.poll();
            vizObjects.put(cur.uniqueID(), cur);
            Value[] fv = fields(cur, "key", "value", "color", "left", "right");
            Value k = fv[0], v = fv[1], c = fv[2];
            String kText = concise(k);
            String vText = concise(v);
            String rbColor = (c instanceof BooleanValue bv) ? (bv.value() ? "black" : "red") : "";
            nodes.add(obj(
                "object_id", cur.uniqueID(),
                "label", kText,
                "sublabel", vText,
                "type_name", "TreeMap.Entry",
                "color", rbColor,
                "fields", List.of(
                    obj("name", "key", "value", kText, "type_name", k == null ? "null" : simple(k.type().name()), "kind", "value"),
                    obj("name", "value", "value", vText, "type_name", v == null ? "null" : simple(v.type().name()), "kind", "value"),
                    obj("name", "color", "value", rbColor.isEmpty() ? "?" : rbColor.toUpperCase(Locale.ROOT), "type_name", "boolean", "kind", "boolean")
                )
            ));
            for (int si = 0; si < 2; si++) {
                String slot = LR_SLOTS.get(si);
                if (fv[3 + si] instanceof ObjectReference child) {
                    boolean back = visited.contains(child.uniqueID());
                    if (!back) {
                        if (visited.size() >= maxNodes) { truncated = true; continue; }
                        visited.add(child.uniqueID());
                        queue.add(child);
                    }
                    edges.add(obj("from", cur.uniqueID(), "to", child.uniqueID(), "label", si == 0 ? "L" : "R", "slot", slot, "back_edge", back));
                }
            }
        }
        return obj("layout", "tree", "root_id", root.uniqueID(), "nodes", nodes, "edges", edges, "truncated", truncated);
    }

    private Map<String, Object> buildJdkLinkedListGraph(ObjectReference list, int maxNodes) {
        Value firstVal = field(list, "first");
        if (!(firstVal instanceof ObjectReference first)) {
            return obj("layout", "linked", "root_id", null, "nodes", List.of(), "edges", List.of(), "truncated", false);
        }
        List<Object> nodes = new ArrayList<>();
        List<Object> edges = new ArrayList<>();
        Set<Long> visited = new HashSet<>();
        ObjectReference cur = first;
        int idx = 0;
        boolean truncated = false;
        while (cur != null) {
            if (!visited.add(cur.uniqueID())) break;
            if (nodes.size() >= maxNodes) { truncated = true; break; }
            vizObjects.put(cur.uniqueID(), cur);
            Value[] fv = fields(cur, "item", "next");
            Value item = fv[0];
            String itemText = concise(item);
            nodes.add(obj(
                "object_id", cur.uniqueID(),
                "label", itemText,
                "sublabel", "[" + idx++ + "]",
                "type_name", "LinkedList.Node",
                "color", "",
                "fields", List.of(
                    obj("name", "item", "value", itemText, "type_name", item == null ? "null" : simple(item.type().name()), "kind", "value")
                )
            ));
            if (fv[1] instanceof ObjectReference next) {
                boolean back = visited.contains(next.uniqueID());
                if (back || nodes.size() < maxNodes) {
                    edges.add(obj("from", cur.uniqueID(), "to", next.uniqueID(), "label", "next", "slot", "next", "back_edge", back));
                }
                cur = back ? null : next;
            } else {
                cur = null;
            }
        }
        return obj("layout", "linked", "root_id", first.uniqueID(), "nodes", nodes, "edges", edges, "truncated", truncated);
    }

    private boolean isSelfField(Field f, ReferenceType owner) {
        if (f.isStatic()) return false;
        String fType = f.typeName();
        String oName = owner.name();
        if (fType.equals(oName)) return true;
        if (owner instanceof ClassType ct) {
            ClassType sup = ct.superclass();
            while (sup != null && !sup.name().equals("java.lang.Object")) {
                if (sup.name().equals(fType)) return true;
                sup = sup.superclass();
            }
        }
        return false;
    }

    private String detectCustomKind(ObjectReference object) {
        ReferenceType type = object.referenceType();
        List<Field> fields = type.allFields().stream().filter(f -> !f.isStatic()).toList();
        List<String> selfNames = new ArrayList<>();
        for (Field f : fields) {
            if (isSelfField(f, type)) {
                String lower = f.name().toLowerCase(Locale.ROOT);
                if (!lower.equals("parent") && !lower.equals("prev") && !lower.equals("previous")) {
                    selfNames.add(lower);
                }
            }
        }
        if (selfNames.contains("left") || selfNames.contains("right") || selfNames.size() == 2) return "tree";
        if (selfNames.contains("next") || selfNames.size() == 1) return "linked";
        // Check if this is a wrapper around a tree/linked root (e.g. class BST { Node root; })
        for (String wrapperField : WRAPPER_FIELDS) {
            if (field(object, wrapperField) instanceof ObjectReference inner && inner.uniqueID() != object.uniqueID()) {
                String innerKind = detectCustomKindDirect(inner.referenceType());
                if (innerKind.equals("tree") || innerKind.equals("linked")) return innerKind;
            }
        }
        return "graph";
    }

    private String detectCustomKindDirect(ReferenceType type) {
        List<String> selfNames = new ArrayList<>();
        for (Field f : type.allFields()) {
            if (isSelfField(f, type)) {
                String lower = f.name().toLowerCase(Locale.ROOT);
                if (!lower.equals("parent") && !lower.equals("prev") && !lower.equals("previous")) {
                    selfNames.add(lower);
                }
            }
        }
        if (selfNames.contains("left") || selfNames.contains("right") || selfNames.size() == 2) return "tree";
        if (selfNames.contains("next") || selfNames.size() == 1) return "linked";
        return "graph";
    }

    private Map<String, Object> buildObjectGraph(ObjectReference root, String layoutMode, int maxNodes, String labelOverride, String edgesOverride) {
        // If root is a wrapper (no self-fields) with a single obvious root/head pointer to a recursive node, start from the wrapper and follow it.
        Set<String> customEdges = new LinkedHashSet<>();
        if (!edgesOverride.isEmpty()) {
            for (String part : edgesOverride.split(",")) {
                String trimmed = part.trim();
                if (!trimmed.isEmpty()) customEdges.add(trimmed);
            }
        }
        List<Object> nodes = new ArrayList<>();
        List<Object> edges = new ArrayList<>();
        Set<Long> visited = new HashSet<>();
        Map<Long, Integer> depths = new HashMap<>();
        Deque<ObjectReference> queue = new ArrayDeque<>();
        visited.add(root.uniqueID());
        depths.put(root.uniqueID(), 0);
        queue.add(root);
        boolean truncated = false;
        int maxDepth = layoutMode.equals("graph") ? 6 : 16;

        while (!queue.isEmpty()) {
            ObjectReference cur = queue.poll();
            int depth = depths.getOrDefault(cur.uniqueID(), 0);
            vizObjects.put(cur.uniqueID(), cur);
            ReferenceType curType = cur.referenceType();
            List<Field> fields = curType.allFields().stream().filter(f -> !f.isStatic()).toList();
            Map<Field, Value> vals = cur.getValues(fields);

            List<Field> selfFields = fields.stream().filter(f -> isSelfField(f, curType)).toList();
            boolean hasSelf = !selfFields.isEmpty();

            String primaryLabel = pickNodeLabel(cur, fields, vals, labelOverride);
            String sublabel = simple(curType.name()) + " #" + cur.uniqueID();
            String rbColor = "";
            List<Object> fieldList = new ArrayList<>();
            for (Field f : fields) {
                Value v = vals.get(f);
                String lower = f.name().toLowerCase(Locale.ROOT);
                if ((lower.equals("color") || lower.equals("red") || lower.equals("isred")) && v instanceof BooleanValue bv) {
                    if (lower.contains("red")) rbColor = bv.value() ? "red" : "black";
                    else rbColor = bv.value() ? "black" : "red";
                }
                Long fieldOid = null;
                boolean fieldExpandable = false;
                List<Object> fieldPreview = List.of();
                if (v instanceof ObjectReference fo
                    && !(fo instanceof StringReference)
                    && !(fo instanceof ClassObjectReference)
                    && !isBoxed(fo.referenceType().name())
                    && !isA(fo.referenceType(), "java.lang.Enum")) {
                    fieldOid = fo.uniqueID();
                    vizObjects.put(fieldOid, fo);
                    fieldExpandable = true;
                    if (!isSelfField(f, curType) && !(fo instanceof ArrayReference)) {
                        fieldPreview = previewFields(fo, 6);
                    }
                }
                fieldList.add(obj(
                    "name", f.name(),
                    "value", concise(v),
                    "type_name", simple(f.typeName()),
                    "kind", v == null ? "null" : v instanceof StringReference ? "string" : v instanceof BooleanValue ? "boolean" : v instanceof PrimitiveValue ? "number" : "object",
                    "object_id", fieldOid,
                    "expandable", fieldExpandable,
                    "preview", fieldPreview
                ));
            }
            nodes.add(obj(
                "object_id", cur.uniqueID(),
                "label", primaryLabel,
                "sublabel", sublabel,
                "type_name", simple(curType.name()),
                "color", rbColor,
                "fields", fieldList
            ));

            if (depth >= maxDepth) continue;

            for (Field f : fields) {
                String fname = f.name();
                String lower = fname.toLowerCase(Locale.ROOT);
                boolean follow;
                if (!customEdges.isEmpty()) {
                    follow = customEdges.contains(fname);
                } else if (hasSelf) {
                    // For recursive node types, follow self-typed fields (skip parent/prev to keep tree clean)
                    // and collections/arrays of objects (e.g. children, neighbors, adj).
                    if (lower.equals("parent") || lower.equals("prev") || lower.equals("previous")) follow = false;
                    else if (isSelfField(f, curType)) follow = true;
                    else follow = lower.equals("children") || lower.equals("neighbors") || lower.equals("neighbours")
                        || lower.equals("edges") || lower.equals("adj") || lower.equals("nexts");
                } else {
                    // Non-recursive object / wrapper: follow reference fields (skip String, boxed, Enum, Class)
                    Value v = vals.get(f);
                    follow = v instanceof ObjectReference o
                        && !(o instanceof StringReference)
                        && !(o instanceof ClassObjectReference)
                        && !isBoxed(o.referenceType().name())
                        && !isA(o.referenceType(), "java.lang.Enum");
                }
                if (!follow) continue;
                Value v = vals.get(f);
                if (v == null) continue;
                if (v instanceof ObjectReference targetObj) {
                    Shape targetShape = shape(targetObj, 0);
                    if (targetShape.kind.equals("array") || targetShape.kind.equals("list") || targetShape.kind.equals("set")) {
                        List<Value> elems = extractSmallElements(targetShape, 16);
                        for (int i = 0; i < elems.size(); i++) {
                            if (elems.get(i) instanceof ObjectReference elemObj
                                && !(elemObj instanceof StringReference)
                                && !isBoxed(elemObj.referenceType().name())) {
                                boolean back = visited.contains(elemObj.uniqueID());
                                if (!back) {
                                    if (visited.size() >= maxNodes) { truncated = true; continue; }
                                    visited.add(elemObj.uniqueID());
                                    depths.put(elemObj.uniqueID(), depth + 1);
                                    queue.add(elemObj);
                                }
                                edges.add(obj("from", cur.uniqueID(), "to", elemObj.uniqueID(), "label", fname + "[" + i + "]", "slot", "", "back_edge", back));
                            }
                        }
                    } else if (!(targetObj instanceof StringReference) && !isBoxed(targetObj.referenceType().name())) {
                        boolean back = visited.contains(targetObj.uniqueID());
                        if (!back) {
                            if (visited.size() >= maxNodes) { truncated = true; continue; }
                            visited.add(targetObj.uniqueID());
                            depths.put(targetObj.uniqueID(), depth + 1);
                            queue.add(targetObj);
                        }
                        String slot = lower.equals("left") || lower.equals("l") ? "left"
                            : lower.equals("right") || lower.equals("r") ? "right"
                            : lower.equals("next") ? "next" : "";
                        String edgeLabel = slot.equals("left") ? "L" : slot.equals("right") ? "R" : fname;
                        edges.add(obj("from", cur.uniqueID(), "to", targetObj.uniqueID(), "label", edgeLabel, "slot", slot, "back_edge", back));
                    }
                }
            }
        }
        return obj("layout", layoutMode, "root_id", root.uniqueID(), "nodes", nodes, "edges", edges, "truncated", truncated);
    }

    private List<Value> extractSmallElements(Shape shape, int limit) {
        if (shape.array != null && !shape.kind.startsWith("map")) {
            return readRingSlice(shape.array, shape.head, 0, Math.min(shape.count, limit));
        }
        List<Value> out = new ArrayList<>();
        if (shape.inline != null) {
            for (int i = 0; i < Math.min(shape.inline.size(), limit); i++) out.add(shape.inline.get(i));
        } else if (shape.kind.equals("set")) {
            for (Value[] pair : mapEntries(shape, limit)) out.add(pair[0]);
        }
        return out;
    }

    private List<Object> previewFields(ObjectReference obj, int limit) {
        List<Object> out = new ArrayList<>();
        try {
            List<Field> fields = obj.referenceType().allFields().stream().filter(f -> !f.isStatic()).toList();
            if (fields.isEmpty()) return out;
            List<Field> slice = fields.subList(0, Math.min(fields.size(), limit));
            Map<Field, Value> vals = obj.getValues(slice);
            for (Field f : slice) {
                Value v = vals.get(f);
                Long foid = null;
                boolean fexp = false;
                if (v instanceof ObjectReference fo
                    && !(fo instanceof StringReference)
                    && !(fo instanceof ClassObjectReference)
                    && !isBoxed(fo.referenceType().name())
                    && !isA(fo.referenceType(), "java.lang.Enum")) {
                    foid = fo.uniqueID();
                    vizObjects.put(foid, fo);
                    fexp = true;
                }
                out.add(obj(
                    "name", f.name(),
                    "value", concise(v),
                    "type_name", simple(f.typeName()),
                    "kind", v == null ? "null" : v instanceof StringReference ? "string" : v instanceof BooleanValue ? "boolean" : v instanceof PrimitiveValue ? "number" : "object",
                    "object_id", foid,
                    "expandable", fexp
                ));
            }
        } catch (Exception ignored) {}
        return out;
    }

    private String peekObjectLabel(ObjectReference obj) {
        try {
            List<Field> fields = obj.referenceType().allFields().stream().filter(f -> !f.isStatic()).toList();
            if (fields.isEmpty()) return null;
            Map<Field, Value> vals = obj.getValues(fields);
            String first = null;
            String second = null;
            for (String preferred : PEEK_PREFERRED) {
                for (Field f : fields) {
                    if (f.name().equalsIgnoreCase(preferred)) {
                        Value v = vals.get(f);
                        if (v instanceof PrimitiveValue || v instanceof StringReference
                            || (v instanceof ObjectReference o && isBoxed(o.referenceType().name()))) {
                            String text = concise(v);
                            if (first == null) first = text;
                            else if (second == null && !text.equals(first)) { second = text; break; }
                        }
                    }
                }
                if (second != null) break;
            }
            if (first != null && second != null) return first + " " + second;
            if (first != null) return first;
            for (Field f : fields) {
                Value v = vals.get(f);
                if (v instanceof PrimitiveValue || v instanceof StringReference) return concise(v);
            }
        } catch (Exception ignored) {}
        return null;
    }

    private String pickNodeLabel(ObjectReference obj, List<Field> fields, Map<Field, Value> vals, String override) {
        if (!override.isEmpty()) {
            for (Field f : fields) {
                if (f.name().equals(override)) return concise(vals.get(f));
            }
        }
        for (String preferred : LABEL_PREFERRED) {
            for (Field f : fields) {
                if (f.name().equalsIgnoreCase(preferred)) {
                    Value v = vals.get(f);
                    if (v == null || v instanceof PrimitiveValue || v instanceof StringReference
                        || (v instanceof ObjectReference o && isBoxed(o.referenceType().name()))) {
                        return concise(v);
                    }
                }
            }
        }
        // If a payload field holds an object (e.g. data: Book #452), peek 1 level inside for its label.
        for (String payload : PAYLOAD_FIELDS) {
            for (Field f : fields) {
                if (f.name().equalsIgnoreCase(payload)) {
                    Value v = vals.get(f);
                    if (v instanceof ObjectReference o
                        && !(o instanceof StringReference)
                        && !(o instanceof ClassObjectReference)
                        && !isBoxed(o.referenceType().name())) {
                        String peeked = peekObjectLabel(o);
                        if (peeked != null && !peeked.isEmpty()) return peeked;
                    }
                }
            }
        }
        for (Field f : fields) {
            Value v = vals.get(f);
            if (v instanceof PrimitiveValue || v instanceof StringReference) return concise(v);
        }
        return simple(obj.referenceType().name());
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
    Value evaluate(String expression) throws Exception {
        String text = expression.trim();
        if (!EVAL_PATTERN.matcher(text).matches())
            throw new IllegalArgumentException("Use a local, field path, or array index; method calls are unsupported");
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
        StringBuilder out = new StringBuilder(text.length() + 2);
        appendQuoted(out, text);
        return out.toString();
    }
    private static void appendQuoted(StringBuilder out, String text) {
        out.append('"');
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\""); case '\\' -> out.append("\\\\");
                case '\n' -> out.append("\\n"); case '\r' -> out.append("\\r"); case '\t' -> out.append("\\t");
                default -> {
                    if (c < 32) {
                        out.append("\\u00");
                        out.append("0123456789abcdef".charAt((c >> 4) & 0xf));
                        out.append("0123456789abcdef".charAt(c & 0xf));
                    } else if (Character.isHighSurrogate(c) && i + 1 < text.length() && Character.isLowSurrogate(text.charAt(i + 1))) {
                        out.append(c).append(text.charAt(++i));
                    } else if (Character.isSurrogate(c)) out.append('\ufffd');
                    else out.append(c);
                }
            }
        }
        out.append('"');
    }
    static String json(Object value) {
        StringBuilder out = new StringBuilder(256);
        writeJson(out, value);
        return out.toString();
    }
    private static void writeJson(StringBuilder out, Object value) {
        if (value == null) { out.append("null"); return; }
        if (value instanceof String string) { appendQuoted(out, string); return; }
        if (value instanceof Number || value instanceof Boolean) { out.append(value); return; }
        if (value instanceof Map<?, ?> map) {
            out.append('{');
            boolean first = true;
            for (var entry : map.entrySet()) {
                if (!first) out.append(',');
                first = false;
                appendQuoted(out, (String)entry.getKey());
                out.append(':');
                writeJson(out, entry.getValue());
            }
            out.append('}');
            return;
        }
        if (value instanceof List<?> list) {
            out.append('[');
            for (int i = 0; i < list.size(); i++) {
                if (i > 0) out.append(',');
                writeJson(out, list.get(i));
            }
            out.append(']');
            return;
        }
        throw new IllegalArgumentException("Unsupported inspection value");
    }
}
