import org.apache.commons.lang3.ArrayUtils;
import org.apache.commons.lang3.StringUtils;
import org.apache.commons.lang3.math.NumberUtils;
import org.apache.commons.lang3.text.StrSubstitutor;
import java.util.Map;

/** Real Commons Lang text, array, number, and template operations. */
@SuppressWarnings("deprecation")
public class LangWorkload {
    static volatile int sink;

    public static void main(String[] args) {
        int total = 0;
        for (int i = 0; i < 3000; i++) {
            total += process(i);
        }
        sink = total;
        System.out.println("text checksum = " + sink);
    }

    static int process(int index) {
        String raw = "  user_" + index + ",  java ,, debugger  ";
        String[] words = StringUtils.stripAll(StringUtils.split(raw, ','));
        ArrayUtils.reverse(words);
        String joined = StringUtils.join(words, " / ");
        String abbreviated = StringUtils.abbreviate(joined, 24);
        int number = NumberUtils.toInt(Integer.toString(index), -1);
        Map<String, String> values = Map.of("name", abbreviated, "id", "" + number);
        String expanded = StrSubstitutor.replace("${id}: ${name}", values);
        return expanded.length() + number;
    }
}
