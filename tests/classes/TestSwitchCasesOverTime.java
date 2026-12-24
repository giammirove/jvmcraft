/** Switches whose cases come one after another, each once the code for those before is compiled. */
public class TestSwitchCasesOverTime {
    static int table(int key, int n) {
        int r = 0;
        switch (key) {
            case 0: for (int i = 0; i < n; i++) r += i; return r;
            case 1: for (int i = 0; i < n; i++) r ^= i * 3; return r;
            case 2: case 3: for (int i = 0; i < n; i++) r = r * 31 + key; return r;
            case 5: { StringBuilder s = new StringBuilder(); for (int i = 0; i < n % 50; i++) s.append(i); return s.length(); }
            case 6: { int[] a = new int[n]; for (int i = 0; i < n; i++) a[i] = i ^ key; for (int x : a) r += x; return r; }
            case 7: synchronized (TestSwitchCasesOverTime.class) { return n + 7; }
            default: return key - n;
        }
    }

    static long lookup(int key, long x) {
        switch (key) {
            case Integer.MIN_VALUE: return x - 1;
            case -100: return x * 3;
            case 7: return x ^ 0x55;
            case 1000: return Long.rotateLeft(x, 5);
            case Integer.MAX_VALUE: return ~x;
            default: return x + key;
        }
    }

    static String name(String s) {
        return switch (s) { case "one" -> "1"; case "two" -> "2"; case "Aa", "BB" -> s + "!"; default -> "?" + s; };
    }

    /** The switch is inlined, with other values below the key on the stack. */
    static int inlined(int a, int key) { return a * (key + 1) + table(key, 10 + (a & 7)); }

    public static void main(String[] args) {
        long sum = 0;
        int[] keys = {2, 0, 7, -5, 6, 1, 3, 4, 100, 5, Integer.MIN_VALUE, Integer.MAX_VALUE};
        for (int key : keys) {
            for (int i = 0; i < 6000; i++) { sum = sum * 31 + table(key, 20 + (i & 15)); sum += inlined(i, key); }
            System.out.println(key + " " + sum);
        }
        for (int key : new int[] {7, 1000, -100, 8, Integer.MIN_VALUE, 0, Integer.MAX_VALUE, -101}) {
            for (int i = 0; i < 20000; i++) sum = lookup(key, sum + i);
            System.out.println(key + " " + sum);
        }
        for (String s : new String[] {"two", "BB", "one", "Aa", "three"}) {
            for (int i = 0; i < 20000; i++) sum += name(s).length();
            System.out.println(name(s) + " " + sum);
        }
        // More cases than the times that a method may trap.
        for (int round = 0; round < 2; round++) for (int key = 0; key < 260; key++) for (int i = 0; i < 1500; i++) sum = sum * 7 + many(key, i);
        System.out.println(sum);
    }

    static int many(int key, int i) {
        switch (key % 130) {
            case 0: return i * 1 + 0; case 1: return i * 8 + 1; case 2: return i * 15 + 2; case 3: return i * 22 + 3;
            case 4: return i * 29 + 4; case 5: return i * 36 + 5; case 6: return i * 43 + 6; case 7: return i * 50 + 7;
            case 8: return i * 57 + 8; case 9: return i * 64 + 9; case 10: return i * 71 + 10; case 11: return i * 78 + 11;
            case 12: return i * 85 + 12; case 13: return i * 92 + 13; case 14: return i * 99 + 14; case 15: return i * 106 + 15;
            case 16: return i * 113 + 16; case 17: return i * 120 + 17; case 18: return i * 127 + 18; case 19: return i * 134 + 19;
            case 20: return i * 141 + 20; case 21: return i * 148 + 21; case 22: return i * 155 + 22; case 23: return i * 162 + 23;
            case 24: return i * 169 + 24; case 25: return i * 176 + 25; case 26: return i * 183 + 26; case 27: return i * 190 + 27;
            case 28: return i * 197 + 28; case 29: return i * 204 + 29; case 30: return i * 211 + 30; case 31: return i * 218 + 31;
            case 32: return i * 225 + 32; case 33: return i * 232 + 33; case 34: return i * 239 + 34; case 35: return i * 246 + 35;
            case 36: return i * 253 + 36; case 37: return i * 260 + 37; case 38: return i * 267 + 38; case 39: return i * 274 + 39;
            case 40: return i * 281 + 40; case 41: return i * 288 + 41; case 42: return i * 295 + 42; case 43: return i * 302 + 43;
            case 44: return i * 309 + 44; case 45: return i * 316 + 45; case 46: return i * 323 + 46; case 47: return i * 330 + 47;
            case 48: return i * 337 + 48; case 49: return i * 344 + 49; case 50: return i * 351 + 50; case 51: return i * 358 + 51;
            case 52: return i * 365 + 52; case 53: return i * 372 + 53; case 54: return i * 379 + 54; case 55: return i * 386 + 55;
            case 56: return i * 393 + 56; case 57: return i * 400 + 57; case 58: return i * 407 + 58; case 59: return i * 414 + 59;
            case 60: return i * 421 + 60; case 61: return i * 428 + 61; case 62: return i * 435 + 62; case 63: return i * 442 + 63;
            case 64: return i * 449 + 64; case 65: return i * 456 + 65; case 66: return i * 463 + 66; case 67: return i * 470 + 67;
            case 68: return i * 477 + 68; case 69: return i * 484 + 69; case 70: return i * 491 + 70; case 71: return i * 498 + 71;
            case 72: return i * 505 + 72; case 73: return i * 512 + 73; case 74: return i * 519 + 74; case 75: return i * 526 + 75;
            case 76: return i * 533 + 76; case 77: return i * 540 + 77; case 78: return i * 547 + 78; case 79: return i * 554 + 79;
            case 80: return i * 561 + 80; case 81: return i * 568 + 81; case 82: return i * 575 + 82; case 83: return i * 582 + 83;
            case 84: return i * 589 + 84; case 85: return i * 596 + 85; case 86: return i * 603 + 86; case 87: return i * 610 + 87;
            case 88: return i * 617 + 88; case 89: return i * 624 + 89; case 90: return i * 631 + 90; case 91: return i * 638 + 91;
            case 92: return i * 645 + 92; case 93: return i * 652 + 93; case 94: return i * 659 + 94; case 95: return i * 666 + 95;
            case 96: return i * 673 + 96; case 97: return i * 680 + 97; case 98: return i * 687 + 98; case 99: return i * 694 + 99;
            case 100: return i * 701 + 100; case 101: return i * 708 + 101; case 102: return i * 715 + 102; case 103: return i * 722 + 103;
            case 104: return i * 729 + 104; case 105: return i * 736 + 105; case 106: return i * 743 + 106; case 107: return i * 750 + 107;
            case 108: return i * 757 + 108; case 109: return i * 764 + 109; case 110: return i * 771 + 110; case 111: return i * 778 + 111;
            case 112: return i * 785 + 112; case 113: return i * 792 + 113; case 114: return i * 799 + 114; case 115: return i * 806 + 115;
            case 116: return i * 813 + 116; case 117: return i * 820 + 117; case 118: return i * 827 + 118; case 119: return i * 834 + 119;
            case 120: return i * 841 + 120; case 121: return i * 848 + 121; case 122: return i * 855 + 122; case 123: return i * 862 + 123;
            case 124: return i * 869 + 124; case 125: return i * 876 + 125; case 126: return i * 883 + 126; case 127: return i * 890 + 127;
            default: return i;
        }
    }
}
