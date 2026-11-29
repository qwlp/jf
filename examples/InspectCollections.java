import java.util.*;

/** Use Java mode; break inside inspect, then expand people, metadata, and mixed. */
public class InspectCollections {
    static volatile int sink;
    enum Status { ACTIVE, AWAY }
    record Point(int x, int y) {}

    static class Named {
        protected final String label;
        Named(String label) { this.label = label; }
    }

    static class Person extends Named {
        private final String name;
        int age;
        Status status = Status.ACTIVE;
        Person friend;
        final List<String> tags = new ArrayList<>();

        Person(String name, int age) {
            super("user:" + name);
            this.name = name;
            this.age = age;
            tags.add("java");
            tags.add("debugger");
        }
    }

    public static void main(String[] args) {
        ArrayList<Person> people = new ArrayList<>();
        people.add(new Person("Ada 🐱", 37));
        people.add(new Person("Grace", 45));
        people.get(0).friend = people.get(1);
        people.get(1).friend = people.get(0);
        LinkedList<String> notes = new LinkedList<>(Arrays.asList("first", null, "third"));
        int[] scores = new int[4096];
        for (int i = 0; i < scores.length; i++) scores[i] = i * 3;
        Map<String, Object> metadata = new LinkedHashMap<>();
        metadata.put("owner", people.get(0));
        metadata.put("origin", new Point(12, 34));
        metadata.put("missing", null);
        metadata.put("self", metadata);
        Object[] mixed = { people, notes, null, scores, Optional.of(people.get(1)) };
        for (int tick = 0; tick < 4; tick++) {
            people.get(0).age++;
            people.get(1).status = (tick & 1) == 0 ? Status.AWAY : Status.ACTIVE;
            scores[tick] += 10;
            sink += inspect(people, scores, metadata, mixed, tick);
        }
        System.out.println("inspection checksum = " + sink);
    }

    static int inspect(ArrayList<Person> people, int[] scores,
                       Map<String, Object> metadata, Object[] mixed, int tick) {
        int age = people.get(0).age; // Break here: all arguments are visible.
        String message = "Round " + tick;
        age += tick; // Step here to inspect the new locals too.
        return age + scores[tick] + message.length() + metadata.size() + mixed.length;
    }
}
