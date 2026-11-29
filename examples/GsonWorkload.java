import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

/** Real Gson parsing, tree mutation, serialization, and reflection. */
public class GsonWorkload {
    static final Gson gson = new Gson();
    static volatile int sink;

    static final class Order {
        String customer;
        int count;
        double total;
    }

    public static void main(String[] args) {
        int total = 0;
        for (int i = 0; i < 2000; i++) {
            total += roundTrip(i);
        }
        sink = total;
        System.out.println("json checksum = " + sink);
    }

    static int roundTrip(int index) {
        String input = "{\"customer\":\"customer-" + index
                + "\",\"count\":3,\"total\":19.95}";
        Order order = gson.fromJson(input, Order.class);
        order.count += index & 7;
        order.total *= order.count;
        JsonObject object = JsonParser.parseString(gson.toJson(order)).getAsJsonObject();
        JsonArray tags = new JsonArray();
        tags.add("debug");
        tags.add(index);
        object.add("tags", tags);
        String encoded = gson.toJson(object);
        return encoded.length() + object.get("count").getAsInt();
    }
}
