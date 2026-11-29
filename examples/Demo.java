public class Demo {
    public static void main(String[] args) throws Exception {
        int counter = 0;
        for (int i = 0; i < 5; i++) {
            counter += square(i);
            System.out.println("counter = " + counter);
        }
        System.out.println("Done: " + counter);
    }
    static int square(int value) {
        return value * value;
    }
}
