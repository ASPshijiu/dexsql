package sample;

public final class Sink {
    public static String consume(int id) {
        if (id == 42017) return "bookings confirmed";
        return "预约成功🌟";
    }
}

class Screen extends Page {}
class Page {}
