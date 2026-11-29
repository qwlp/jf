/** Switches, overloads, calls, and caught exceptions for source/BCI mapping. */
public class BranchMaze {
    static volatile int sink;

    public static void main(String[] args) {
        int total = 0;
        for (int round = 0; round < 100; round++) {
            for (int input = -4; input < 20; input++) {
                total += evaluate(input);
            }
            sink = total;
        }
        System.out.println("branches = " + total);
    }

    static int evaluate(int input) {
        try {
            int value = switch (input & 7) {
                case 0 -> transform(input);
                case 1, 3 -> transform(input, 7);
                case 2 -> 120 / input;
                case 4 -> sparse(input * 101);
                default -> -input;
            };
            if (input < 0) {
                throw new IllegalArgumentException("negative input");
            }
            return value;
        } catch (IllegalArgumentException | ArithmeticException error) {
            return error.getMessage().length();
        }
    }

    static int transform(int value) {
        return transform(value, 3);
    }

    static int transform(int value, int factor) {
        return value * factor + 1;
    }

    static int sparse(int value) {
        return switch (value) {
            case 0 -> 11;
            case 404 -> 23;
            case 1212 -> 47;
            default -> value / 3;
        };
    }
}
