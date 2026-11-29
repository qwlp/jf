import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;

/** Embedded H2: transactions, indexes, joins, aggregation, and rollback. */
public class H2Workload {
    static volatile long sink;

    public static void main(String[] args) throws SQLException {
        try (Connection connection = DriverManager.getConnection("jdbc:h2:mem:jf_examples")) {
            connection.setAutoCommit(false);
            createSchema(connection);
            insertOrders(connection);
            for (int round = 0; round < 40; round++) {
                sink += queryTotals(connection, round % 5);
            }
            connection.rollback();
            System.out.println("query checksum = " + sink);
        }
    }

    static void createSchema(Connection connection) throws SQLException {
        try (var statement = connection.createStatement()) {
            statement.execute("CREATE TABLE customers(id INT PRIMARY KEY, name VARCHAR)");
            statement.execute("CREATE TABLE orders(id INT PRIMARY KEY, customer_id INT, amount INT)");
            statement.execute("CREATE INDEX orders_customer ON orders(customer_id)");
            statement.execute("INSERT INTO customers SELECT X, 'customer-' || X FROM SYSTEM_RANGE(0, 19)");
        }
    }

    static void insertOrders(Connection connection) throws SQLException {
        try (PreparedStatement statement = connection.prepareStatement("INSERT INTO orders VALUES(?, ?, ?)")) {
            for (int i = 0; i < 500; i++) {
                statement.setInt(1, i);
                statement.setInt(2, i % 20);
                statement.setInt(3, 10 + i % 79);
                statement.addBatch();
            }
            statement.executeBatch();
            connection.commit();
        }
    }

    static long queryTotals(Connection connection, int minimum) throws SQLException {
        String sql = "SELECT c.name, SUM(o.amount) AS total FROM customers c "
                + "JOIN orders o ON o.customer_id = c.id WHERE c.id >= ? "
                + "GROUP BY c.name ORDER BY total DESC";
        long sum = 0;
        try (PreparedStatement statement = connection.prepareStatement(sql)) {
            statement.setInt(1, minimum);
            try (ResultSet rows = statement.executeQuery()) {
                while (rows.next()) {
                    sum += rows.getLong("total");
                }
            }
        }
        return sum;
    }
}
