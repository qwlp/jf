/** Start native mode at mix or checksum; inspect branches and register changes. */
public class JitLoops {
    static volatile long sink;

    public static void main(String[] args) {
        long total = 0;
        for (int round = 0; round < 200; round++) {
            total += checksum(round);
            sink = total;
        }
        System.out.println("checksum = " + total);
    }

    static long checksum(int seed) {
        long value = seed + 1;
        for (int i = 0; i < 256; i++) {
            value = mix(value, i);
        }
        return value;
    }

    static long mix(long value, int index) {
        long rotated = Long.rotateLeft(value ^ index, 7);
        if ((index & 3) == 0) {
            return rotated * 31 + index;
        }
        return rotated ^ 0x9e3779b97f4a7c15L;
    }
}
