import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;

/** Two JVM threads: leave the native thread-lock icon OFF to allow handoffs. */
public class ThreadHandoff {
    static final BlockingQueue<Integer> queue = new ArrayBlockingQueue<>(4);
    static volatile int produced;
    static volatile int consumed;
    static volatile long checksum;

    public static void main(String[] args) throws InterruptedException {
        Thread producer = new Thread(ThreadHandoff::produce, "example-producer");
        Thread consumer = new Thread(ThreadHandoff::consume, "example-consumer");
        producer.start();
        consumer.start();
        producer.join();
        consumer.join();
        System.out.println("produced=" + produced + " consumed=" + consumed
                + " checksum=" + checksum);
    }

    static void produce() {
        try {
            for (int i = 1; i <= 64; i++) {
                queue.put(calculate(i));
                produced = i;
            }
            queue.put(-1);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
        }
    }

    static int calculate(int input) {
        return input * input + 7;
    }

    static void consume() {
        try {
            int value;
            while ((value = queue.take()) != -1) {
                checksum += value;
                consumed++;
            }
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
        }
    }
}
