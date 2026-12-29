package sample;

public final class Entry extends Screen {
    private int clicks;

    public String post(int id) {
        clicks += id;
        return Sink.consume(id);
    }

    public int count() {
        return clicks;
    }

    public int select(int x) {
        switch (x) {
            case 1: return 10;
            case 2: return 20;
            case 3: return 30;
            default: return 0;
        }
    }
}

class Other {
    public String post(int id) {
        return Sink.consume(id);
    }
}
