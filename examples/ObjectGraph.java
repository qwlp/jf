import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;

/** Allocations, collection mutation, nested objects, and changing locals. */
public class ObjectGraph {
    static volatile int sink;

    static final class Account {
        final String name;
        int balance;
        final List<Integer> history = new ArrayList<>();

        Account(String name, int balance) {
            this.name = name;
            this.balance = balance;
        }
    }

    public static void main(String[] args) {
        for (int round = 0; round < 100; round++) {
            List<Account> accounts = createAccounts(round);
            for (int day = 0; day < 12; day++) {
                update(accounts, day);
            }
            accounts.sort(Comparator.comparingInt(account -> account.balance));
            sink = total(accounts);
        }
        System.out.println("balance = " + sink);
    }

    static List<Account> createAccounts(int seed) {
        List<Account> accounts = new ArrayList<>();
        for (int i = 0; i < 8; i++) {
            accounts.add(new Account("account-" + i, seed + i * 100));
        }
        return accounts;
    }

    static void update(List<Account> accounts, int day) {
        for (Account account : accounts) {
            int delta = (account.balance + day) % 31 - 10;
            account.balance += delta;
            account.history.add(delta);
        }
    }

    static int total(List<Account> accounts) {
        int result = 0;
        for (Account account : accounts) {
            result += account.balance;
        }
        return result;
    }
}
