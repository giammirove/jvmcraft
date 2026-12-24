/** One method for each rule of C2 about numbers, and some about control. */
public class TestC2Arith {
    static int t0(int x) { return x * (2); }
    static int t1(int x) { return x / (2); }
    static int t2(int x) { return x % (2); }
    static int t3(int x) { return (x & 0xffff) / (2) + (x & 0xffff) % (2); }
    static boolean t4(int x) { return x + (2) == 5; }
    static boolean t5(int x) { return (x & (2)) == (2); }
    static boolean t6(int x, int y) { return (2) > x - y; }
    static int t7(int x) { return x * (3); }
    static int t8(int x) { return x / (3); }
    static int t9(int x) { return x % (3); }
    static int t10(int x) { return (x & 0xffff) / (3) + (x & 0xffff) % (3); }
    static boolean t11(int x) { return x + (3) == 5; }
    static boolean t12(int x) { return (x & (3)) == (3); }
    static boolean t13(int x, int y) { return (3) > x - y; }
    static int t14(int x) { return x * (-1); }
    static int t15(int x) { return x / (-1); }
    static int t16(int x) { return x % (-1); }
    static int t17(int x) { return (x & 0xffff) / (-1) + (x & 0xffff) % (-1); }
    static boolean t18(int x) { return x + (-1) == 5; }
    static boolean t19(int x) { return (x & (-1)) == (-1); }
    static boolean t20(int x, int y) { return (-1) > x - y; }
    static int t21(int x) { return x * (-2); }
    static int t22(int x) { return x / (-2); }
    static int t23(int x) { return x % (-2); }
    static int t24(int x) { return (x & 0xffff) / (-2) + (x & 0xffff) % (-2); }
    static boolean t25(int x) { return x + (-2) == 5; }
    static boolean t26(int x) { return (x & (-2)) == (-2); }
    static boolean t27(int x, int y) { return (-2) > x - y; }
    static int t28(int x) { return x * (5); }
    static int t29(int x) { return x / (5); }
    static int t30(int x) { return x % (5); }
    static int t31(int x) { return (x & 0xffff) / (5) + (x & 0xffff) % (5); }
    static boolean t32(int x) { return x + (5) == 5; }
    static boolean t33(int x) { return (x & (5)) == (5); }
    static boolean t34(int x, int y) { return (5) > x - y; }
    static int t35(int x) { return x * (7); }
    static int t36(int x) { return x / (7); }
    static int t37(int x) { return x % (7); }
    static int t38(int x) { return (x & 0xffff) / (7) + (x & 0xffff) % (7); }
    static boolean t39(int x) { return x + (7) == 5; }
    static boolean t40(int x) { return (x & (7)) == (7); }
    static boolean t41(int x, int y) { return (7) > x - y; }
    static int t42(int x) { return x * (-7); }
    static int t43(int x) { return x / (-7); }
    static int t44(int x) { return x % (-7); }
    static int t45(int x) { return (x & 0xffff) / (-7) + (x & 0xffff) % (-7); }
    static boolean t46(int x) { return x + (-7) == 5; }
    static boolean t47(int x) { return (x & (-7)) == (-7); }
    static boolean t48(int x, int y) { return (-7) > x - y; }
    static int t49(int x) { return x * (10); }
    static int t50(int x) { return x / (10); }
    static int t51(int x) { return x % (10); }
    static int t52(int x) { return (x & 0xffff) / (10) + (x & 0xffff) % (10); }
    static boolean t53(int x) { return x + (10) == 5; }
    static boolean t54(int x) { return (x & (10)) == (10); }
    static boolean t55(int x, int y) { return (10) > x - y; }
    static int t56(int x) { return x * (12); }
    static int t57(int x) { return x / (12); }
    static int t58(int x) { return x % (12); }
    static int t59(int x) { return (x & 0xffff) / (12) + (x & 0xffff) % (12); }
    static boolean t60(int x) { return x + (12) == 5; }
    static boolean t61(int x) { return (x & (12)) == (12); }
    static boolean t62(int x, int y) { return (12) > x - y; }
    static int t63(int x) { return x * (31); }
    static int t64(int x) { return x / (31); }
    static int t65(int x) { return x % (31); }
    static int t66(int x) { return (x & 0xffff) / (31) + (x & 0xffff) % (31); }
    static boolean t67(int x) { return x + (31) == 5; }
    static boolean t68(int x) { return (x & (31)) == (31); }
    static boolean t69(int x, int y) { return (31) > x - y; }
    static int t70(int x) { return x * (-31); }
    static int t71(int x) { return x / (-31); }
    static int t72(int x) { return x % (-31); }
    static int t73(int x) { return (x & 0xffff) / (-31) + (x & 0xffff) % (-31); }
    static boolean t74(int x) { return x + (-31) == 5; }
    static boolean t75(int x) { return (x & (-31)) == (-31); }
    static boolean t76(int x, int y) { return (-31) > x - y; }
    static int t77(int x) { return x * (64); }
    static int t78(int x) { return x / (64); }
    static int t79(int x) { return x % (64); }
    static int t80(int x) { return (x & 0xffff) / (64) + (x & 0xffff) % (64); }
    static boolean t81(int x) { return x + (64) == 5; }
    static boolean t82(int x) { return (x & (64)) == (64); }
    static boolean t83(int x, int y) { return (64) > x - y; }
    static int t84(int x) { return x * (100); }
    static int t85(int x) { return x / (100); }
    static int t86(int x) { return x % (100); }
    static int t87(int x) { return (x & 0xffff) / (100) + (x & 0xffff) % (100); }
    static boolean t88(int x) { return x + (100) == 5; }
    static boolean t89(int x) { return (x & (100)) == (100); }
    static boolean t90(int x, int y) { return (100) > x - y; }
    static int t91(int x) { return x * (-64); }
    static int t92(int x) { return x / (-64); }
    static int t93(int x) { return x % (-64); }
    static int t94(int x) { return (x & 0xffff) / (-64) + (x & 0xffff) % (-64); }
    static boolean t95(int x) { return x + (-64) == 5; }
    static boolean t96(int x) { return (x & (-64)) == (-64); }
    static boolean t97(int x, int y) { return (-64) > x - y; }
    static int t98(int x) { return x * (1000003); }
    static int t99(int x) { return x / (1000003); }
    static int t100(int x) { return x % (1000003); }
    static int t101(int x) { return (x & 0xffff) / (1000003) + (x & 0xffff) % (1000003); }
    static boolean t102(int x) { return x + (1000003) == 5; }
    static boolean t103(int x) { return (x & (1000003)) == (1000003); }
    static boolean t104(int x, int y) { return (1000003) > x - y; }
    static int t105(int x) { return x * (2147483647); }
    static int t106(int x) { return x / (2147483647); }
    static int t107(int x) { return x % (2147483647); }
    static int t108(int x) { return (x & 0xffff) / (2147483647) + (x & 0xffff) % (2147483647); }
    static boolean t109(int x) { return x + (2147483647) == 5; }
    static boolean t110(int x) { return (x & (2147483647)) == (2147483647); }
    static boolean t111(int x, int y) { return (2147483647) > x - y; }
    static int t112(int x) { return x * (-2147483648); }
    static int t113(int x) { return x / (-2147483648); }
    static int t114(int x) { return x % (-2147483648); }
    static int t115(int x) { return (x & 0xffff) / (-2147483648) + (x & 0xffff) % (-2147483648); }
    static boolean t116(int x) { return x + (-2147483648) == 5; }
    static boolean t117(int x) { return (x & (-2147483648)) == (-2147483648); }
    static boolean t118(int x, int y) { return (-2147483648) > x - y; }
    static int t119(int x) { return (x << 1) << 1; }
    static int t120(int x) { return (x << 1) >> 1; }
    static int t121(int x) { return (x << 1) >>> 1; }
    static int t122(int x) { return (x >> 1) << 1; }
    static int t123(int x) { return (x >> 1) >> 1; }
    static int t124(int x) { return (x >> 1) >>> 1; }
    static int t125(int x) { return (x >>> 1) << 1; }
    static int t126(int x) { return (x >>> 1) >> 1; }
    static int t127(int x) { return (x >>> 1) >>> 1; }
    static int t128(int x) { return ((x + 77) << 1) + ((x & 0xff0) >> 1) + ((x & -256) >>> 1) + ((x & 0xffffff) << 1); }
    static int t129(int x) { return ((x >> 1) & 0xff) ^ ((x >>> 1) & 0xffff); }
    static int t130(int x) { return (x << 3) << 5; }
    static int t131(int x) { return (x << 3) >> 5; }
    static int t132(int x) { return (x << 3) >>> 5; }
    static int t133(int x) { return (x >> 3) << 5; }
    static int t134(int x) { return (x >> 3) >> 5; }
    static int t135(int x) { return (x >> 3) >>> 5; }
    static int t136(int x) { return (x >>> 3) << 5; }
    static int t137(int x) { return (x >>> 3) >> 5; }
    static int t138(int x) { return (x >>> 3) >>> 5; }
    static int t139(int x) { return ((x + 77) << 3) + ((x & 0xff0) >> 5) + ((x & -256) >>> 3) + ((x & 0xffffff) << 5); }
    static int t140(int x) { return ((x >> 3) & 0xff) ^ ((x >>> 5) & 0xffff); }
    static int t141(int x) { return (x << 5) << 3; }
    static int t142(int x) { return (x << 5) >> 3; }
    static int t143(int x) { return (x << 5) >>> 3; }
    static int t144(int x) { return (x >> 5) << 3; }
    static int t145(int x) { return (x >> 5) >> 3; }
    static int t146(int x) { return (x >> 5) >>> 3; }
    static int t147(int x) { return (x >>> 5) << 3; }
    static int t148(int x) { return (x >>> 5) >> 3; }
    static int t149(int x) { return (x >>> 5) >>> 3; }
    static int t150(int x) { return ((x + 77) << 5) + ((x & 0xff0) >> 3) + ((x & -256) >>> 5) + ((x & 0xffffff) << 3); }
    static int t151(int x) { return ((x >> 5) & 0xff) ^ ((x >>> 3) & 0xffff); }
    static int t152(int x) { return (x << 24) << 24; }
    static int t153(int x) { return (x << 24) >> 24; }
    static int t154(int x) { return (x << 24) >>> 24; }
    static int t155(int x) { return (x >> 24) << 24; }
    static int t156(int x) { return (x >> 24) >> 24; }
    static int t157(int x) { return (x >> 24) >>> 24; }
    static int t158(int x) { return (x >>> 24) << 24; }
    static int t159(int x) { return (x >>> 24) >> 24; }
    static int t160(int x) { return (x >>> 24) >>> 24; }
    static int t161(int x) { return ((x + 77) << 24) + ((x & 0xff0) >> 24) + ((x & -256) >>> 24) + ((x & 0xffffff) << 24); }
    static int t162(int x) { return ((x >> 24) & 0xff) ^ ((x >>> 24) & 0xffff); }
    static int t163(int x) { return (x << 16) << 24; }
    static int t164(int x) { return (x << 16) >> 24; }
    static int t165(int x) { return (x << 16) >>> 24; }
    static int t166(int x) { return (x >> 16) << 24; }
    static int t167(int x) { return (x >> 16) >> 24; }
    static int t168(int x) { return (x >> 16) >>> 24; }
    static int t169(int x) { return (x >>> 16) << 24; }
    static int t170(int x) { return (x >>> 16) >> 24; }
    static int t171(int x) { return (x >>> 16) >>> 24; }
    static int t172(int x) { return ((x + 77) << 16) + ((x & 0xff0) >> 24) + ((x & -256) >>> 16) + ((x & 0xffffff) << 24); }
    static int t173(int x) { return ((x >> 16) & 0xff) ^ ((x >>> 24) & 0xffff); }
    static int t174(int x) { return (x << 31) << 31; }
    static int t175(int x) { return (x << 31) >> 31; }
    static int t176(int x) { return (x << 31) >>> 31; }
    static int t177(int x) { return (x >> 31) << 31; }
    static int t178(int x) { return (x >> 31) >> 31; }
    static int t179(int x) { return (x >> 31) >>> 31; }
    static int t180(int x) { return (x >>> 31) << 31; }
    static int t181(int x) { return (x >>> 31) >> 31; }
    static int t182(int x) { return (x >>> 31) >>> 31; }
    static int t183(int x) { return ((x + 77) << 31) + ((x & 0xff0) >> 31) + ((x & -256) >>> 31) + ((x & 0xffffff) << 31); }
    static int t184(int x) { return ((x >> 31) & 0xff) ^ ((x >>> 31) & 0xffff); }
    static int t185(int x) { return (x << 8) << 60; }
    static int t186(int x) { return (x << 8) >> 60; }
    static int t187(int x) { return (x << 8) >>> 60; }
    static int t188(int x) { return (x >> 8) << 60; }
    static int t189(int x) { return (x >> 8) >> 60; }
    static int t190(int x) { return (x >> 8) >>> 60; }
    static int t191(int x) { return (x >>> 8) << 60; }
    static int t192(int x) { return (x >>> 8) >> 60; }
    static int t193(int x) { return (x >>> 8) >>> 60; }
    static int t194(int x) { return ((x + 77) << 8) + ((x & 0xff0) >> 60) + ((x & -256) >>> 8) + ((x & 0xffffff) << 60); }
    static int t195(int x) { return ((x >> 8) & 0xff) ^ ((x >>> 60) & 0xffff); }
    static int t196(int x) { return (x << 33) << 2; }
    static int t197(int x) { return (x << 33) >> 2; }
    static int t198(int x) { return (x << 33) >>> 2; }
    static int t199(int x) { return (x >> 33) << 2; }
    static int t200(int x) { return (x >> 33) >> 2; }
    static int t201(int x) { return (x >> 33) >>> 2; }
    static int t202(int x) { return (x >>> 33) << 2; }
    static int t203(int x) { return (x >>> 33) >> 2; }
    static int t204(int x) { return (x >>> 33) >>> 2; }
    static int t205(int x) { return ((x + 77) << 33) + ((x & 0xff0) >> 2) + ((x & -256) >>> 33) + ((x & 0xffffff) << 2); }
    static int t206(int x) { return ((x >> 33) & 0xff) ^ ((x >>> 2) & 0xffff); }
    static int t207(int x, int y) { return x + 1 + 2 + y + 3; }
    static int t208(int x, int y) { return (x + 5) + (y + 6); }
    static int t209(int x, int y) { return (x - y) + y; }
    static int t210(int x, int y) { return x + (y - x); }
    static int t211(int x, int y) { return (x + y) - y; }
    static int t212(int x, int y) { return (x + y) - x; }
    static int t213(int x, int y) { return 0 - (0 - x); }
    static int t214(int x, int y) { return x - (x + y); }
    static int t215(int x, int y) { return (x + 3) - (y + 4); }
    static int t216(int x, int y) { return 10 - (x + 4); }
    static int t217(int x, int y) { return (10 - x) + 5; }
    static int t218(int x, int y) { return (10 - x) + y; }
    static int t219(int x, int y) { return 0 - (x - y); }
    static int t220(int x, int y) { return x - (y - 9); }
    static int t221(int x, int y) { return x * y + x * 3; }
    static int t222(int x, int y) { return x * y - y * 5; }
    static int t223(int x, int y) { return (x + y) - (y + 7 * x); }
    static int t224(int x, int y) { return 0 - (x >> 31); }
    static int t225(int x, int y) { return x & y & x; }
    static int t226(int x, int y) { return (x | 3) | 4; }
    static int t227(int x, int y) { return (x ^ 5) ^ y ^ 5; }
    static int t228(int x, int y) { return x ^ x; }
    static int t229(int x, int y) { return x - x; }
    static int t230(int x, int y) { return (x & 0xff) & 0xf; }
    static int t231(int x, int y) { return -(-x); }
    static int t232(int x, int y) { return ~(~x); }
    static int t233(int x, int y) { return (x - y) + (y + x); }
    static int t234(int x, int y) { return x * 2 * 3 * y * 5; }
    static int t235(int x, int y) { return (x & 7) & 255; }
    static int t236(int x, int y) { return x - 1 - y - 1; }
    static boolean t237(int x, int y) { return x + Integer.MIN_VALUE < y + Integer.MIN_VALUE; }
    static boolean t238(int x) { return x + Integer.MIN_VALUE < 100; }
    static boolean t239(int x) { return 9 < x; }
    static int t240(int x, int y) { int r = 0; if (x < y) r = 1; else r = 2; return r * 3; }
    static boolean t241(int x) { return (x & 15) < 16; }
    static int t242(int x, int y) { boolean a = x < y, b = y < 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t243(int x, int y) { return x + Integer.MIN_VALUE <= y + Integer.MIN_VALUE; }
    static boolean t244(int x) { return x + Integer.MIN_VALUE <= 100; }
    static boolean t245(int x) { return 9 <= x; }
    static int t246(int x, int y) { int r = 0; if (x <= y) r = 1; else r = 2; return r * 3; }
    static boolean t247(int x) { return (x & 15) <= 16; }
    static int t248(int x, int y) { boolean a = x <= y, b = y <= 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t249(int x, int y) { return x + Integer.MIN_VALUE > y + Integer.MIN_VALUE; }
    static boolean t250(int x) { return x + Integer.MIN_VALUE > 100; }
    static boolean t251(int x) { return 9 > x; }
    static int t252(int x, int y) { int r = 0; if (x > y) r = 1; else r = 2; return r * 3; }
    static boolean t253(int x) { return (x & 15) > 16; }
    static int t254(int x, int y) { boolean a = x > y, b = y > 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t255(int x, int y) { return x + Integer.MIN_VALUE >= y + Integer.MIN_VALUE; }
    static boolean t256(int x) { return x + Integer.MIN_VALUE >= 100; }
    static boolean t257(int x) { return 9 >= x; }
    static int t258(int x, int y) { int r = 0; if (x >= y) r = 1; else r = 2; return r * 3; }
    static boolean t259(int x) { return (x & 15) >= 16; }
    static int t260(int x, int y) { boolean a = x >= y, b = y >= 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t261(int x, int y) { return x + Integer.MIN_VALUE == y + Integer.MIN_VALUE; }
    static boolean t262(int x) { return x + Integer.MIN_VALUE == 100; }
    static boolean t263(int x) { return 9 == x; }
    static int t264(int x, int y) { int r = 0; if (x == y) r = 1; else r = 2; return r * 3; }
    static boolean t265(int x) { return (x & 15) == 16; }
    static int t266(int x, int y) { boolean a = x == y, b = y == 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t267(int x, int y) { return x + Integer.MIN_VALUE != y + Integer.MIN_VALUE; }
    static boolean t268(int x) { return x + Integer.MIN_VALUE != 100; }
    static boolean t269(int x) { return 9 != x; }
    static int t270(int x, int y) { int r = 0; if (x != y) r = 1; else r = 2; return r * 3; }
    static boolean t271(int x) { return (x & 15) != 16; }
    static int t272(int x, int y) { boolean a = x != y, b = y != 3; return a == b ? 5 : a ? 6 : 7; }
    static long t273(long x) { return x * (2L); }
    static long t274(long x) { return x / (2L); }
    static long t275(long x) { return x % (2L); }
    static long t276(long x) { return (x & 0xffffL) / (2L) + (x & 0xffffL) % (2L); }
    static boolean t277(long x) { return x + (2L) == 5L; }
    static boolean t278(long x) { return (x & (2L)) == (2L); }
    static boolean t279(long x, long y) { return (2L) > x - y; }
    static long t280(long x) { return x * (3L); }
    static long t281(long x) { return x / (3L); }
    static long t282(long x) { return x % (3L); }
    static long t283(long x) { return (x & 0xffffL) / (3L) + (x & 0xffffL) % (3L); }
    static boolean t284(long x) { return x + (3L) == 5L; }
    static boolean t285(long x) { return (x & (3L)) == (3L); }
    static boolean t286(long x, long y) { return (3L) > x - y; }
    static long t287(long x) { return x * (-1L); }
    static long t288(long x) { return x / (-1L); }
    static long t289(long x) { return x % (-1L); }
    static long t290(long x) { return (x & 0xffffL) / (-1L) + (x & 0xffffL) % (-1L); }
    static boolean t291(long x) { return x + (-1L) == 5L; }
    static boolean t292(long x) { return (x & (-1L)) == (-1L); }
    static boolean t293(long x, long y) { return (-1L) > x - y; }
    static long t294(long x) { return x * (-2L); }
    static long t295(long x) { return x / (-2L); }
    static long t296(long x) { return x % (-2L); }
    static long t297(long x) { return (x & 0xffffL) / (-2L) + (x & 0xffffL) % (-2L); }
    static boolean t298(long x) { return x + (-2L) == 5L; }
    static boolean t299(long x) { return (x & (-2L)) == (-2L); }
    static boolean t300(long x, long y) { return (-2L) > x - y; }
    static long t301(long x) { return x * (5L); }
    static long t302(long x) { return x / (5L); }
    static long t303(long x) { return x % (5L); }
    static long t304(long x) { return (x & 0xffffL) / (5L) + (x & 0xffffL) % (5L); }
    static boolean t305(long x) { return x + (5L) == 5L; }
    static boolean t306(long x) { return (x & (5L)) == (5L); }
    static boolean t307(long x, long y) { return (5L) > x - y; }
    static long t308(long x) { return x * (7L); }
    static long t309(long x) { return x / (7L); }
    static long t310(long x) { return x % (7L); }
    static long t311(long x) { return (x & 0xffffL) / (7L) + (x & 0xffffL) % (7L); }
    static boolean t312(long x) { return x + (7L) == 5L; }
    static boolean t313(long x) { return (x & (7L)) == (7L); }
    static boolean t314(long x, long y) { return (7L) > x - y; }
    static long t315(long x) { return x * (-7L); }
    static long t316(long x) { return x / (-7L); }
    static long t317(long x) { return x % (-7L); }
    static long t318(long x) { return (x & 0xffffL) / (-7L) + (x & 0xffffL) % (-7L); }
    static boolean t319(long x) { return x + (-7L) == 5L; }
    static boolean t320(long x) { return (x & (-7L)) == (-7L); }
    static boolean t321(long x, long y) { return (-7L) > x - y; }
    static long t322(long x) { return x * (10L); }
    static long t323(long x) { return x / (10L); }
    static long t324(long x) { return x % (10L); }
    static long t325(long x) { return (x & 0xffffL) / (10L) + (x & 0xffffL) % (10L); }
    static boolean t326(long x) { return x + (10L) == 5L; }
    static boolean t327(long x) { return (x & (10L)) == (10L); }
    static boolean t328(long x, long y) { return (10L) > x - y; }
    static long t329(long x) { return x * (12L); }
    static long t330(long x) { return x / (12L); }
    static long t331(long x) { return x % (12L); }
    static long t332(long x) { return (x & 0xffffL) / (12L) + (x & 0xffffL) % (12L); }
    static boolean t333(long x) { return x + (12L) == 5L; }
    static boolean t334(long x) { return (x & (12L)) == (12L); }
    static boolean t335(long x, long y) { return (12L) > x - y; }
    static long t336(long x) { return x * (31L); }
    static long t337(long x) { return x / (31L); }
    static long t338(long x) { return x % (31L); }
    static long t339(long x) { return (x & 0xffffL) / (31L) + (x & 0xffffL) % (31L); }
    static boolean t340(long x) { return x + (31L) == 5L; }
    static boolean t341(long x) { return (x & (31L)) == (31L); }
    static boolean t342(long x, long y) { return (31L) > x - y; }
    static long t343(long x) { return x * (-31L); }
    static long t344(long x) { return x / (-31L); }
    static long t345(long x) { return x % (-31L); }
    static long t346(long x) { return (x & 0xffffL) / (-31L) + (x & 0xffffL) % (-31L); }
    static boolean t347(long x) { return x + (-31L) == 5L; }
    static boolean t348(long x) { return (x & (-31L)) == (-31L); }
    static boolean t349(long x, long y) { return (-31L) > x - y; }
    static long t350(long x) { return x * (64L); }
    static long t351(long x) { return x / (64L); }
    static long t352(long x) { return x % (64L); }
    static long t353(long x) { return (x & 0xffffL) / (64L) + (x & 0xffffL) % (64L); }
    static boolean t354(long x) { return x + (64L) == 5L; }
    static boolean t355(long x) { return (x & (64L)) == (64L); }
    static boolean t356(long x, long y) { return (64L) > x - y; }
    static long t357(long x) { return x * (100L); }
    static long t358(long x) { return x / (100L); }
    static long t359(long x) { return x % (100L); }
    static long t360(long x) { return (x & 0xffffL) / (100L) + (x & 0xffffL) % (100L); }
    static boolean t361(long x) { return x + (100L) == 5L; }
    static boolean t362(long x) { return (x & (100L)) == (100L); }
    static boolean t363(long x, long y) { return (100L) > x - y; }
    static long t364(long x) { return x * (-64L); }
    static long t365(long x) { return x / (-64L); }
    static long t366(long x) { return x % (-64L); }
    static long t367(long x) { return (x & 0xffffL) / (-64L) + (x & 0xffffL) % (-64L); }
    static boolean t368(long x) { return x + (-64L) == 5L; }
    static boolean t369(long x) { return (x & (-64L)) == (-64L); }
    static boolean t370(long x, long y) { return (-64L) > x - y; }
    static long t371(long x) { return x * (1000003L); }
    static long t372(long x) { return x / (1000003L); }
    static long t373(long x) { return x % (1000003L); }
    static long t374(long x) { return (x & 0xffffL) / (1000003L) + (x & 0xffffL) % (1000003L); }
    static boolean t375(long x) { return x + (1000003L) == 5L; }
    static boolean t376(long x) { return (x & (1000003L)) == (1000003L); }
    static boolean t377(long x, long y) { return (1000003L) > x - y; }
    static long t378(long x) { return x * (2147483647L); }
    static long t379(long x) { return x / (2147483647L); }
    static long t380(long x) { return x % (2147483647L); }
    static long t381(long x) { return (x & 0xffffL) / (2147483647L) + (x & 0xffffL) % (2147483647L); }
    static boolean t382(long x) { return x + (2147483647L) == 5L; }
    static boolean t383(long x) { return (x & (2147483647L)) == (2147483647L); }
    static boolean t384(long x, long y) { return (2147483647L) > x - y; }
    static long t385(long x) { return x * (-2147483648L); }
    static long t386(long x) { return x / (-2147483648L); }
    static long t387(long x) { return x % (-2147483648L); }
    static long t388(long x) { return (x & 0xffffL) / (-2147483648L) + (x & 0xffffL) % (-2147483648L); }
    static boolean t389(long x) { return x + (-2147483648L) == 5L; }
    static boolean t390(long x) { return (x & (-2147483648L)) == (-2147483648L); }
    static boolean t391(long x, long y) { return (-2147483648L) > x - y; }
    static long t392(long x) { return x * (1099511627776L); }
    static long t393(long x) { return x / (1099511627776L); }
    static long t394(long x) { return x % (1099511627776L); }
    static long t395(long x) { return (x & 0xffffL) / (1099511627776L) + (x & 0xffffL) % (1099511627776L); }
    static boolean t396(long x) { return x + (1099511627776L) == 5L; }
    static boolean t397(long x) { return (x & (1099511627776L)) == (1099511627776L); }
    static boolean t398(long x, long y) { return (1099511627776L) > x - y; }
    static long t399(long x) { return x * (4611686018427387905L); }
    static long t400(long x) { return x / (4611686018427387905L); }
    static long t401(long x) { return x % (4611686018427387905L); }
    static long t402(long x) { return (x & 0xffffL) / (4611686018427387905L) + (x & 0xffffL) % (4611686018427387905L); }
    static boolean t403(long x) { return x + (4611686018427387905L) == 5L; }
    static boolean t404(long x) { return (x & (4611686018427387905L)) == (4611686018427387905L); }
    static boolean t405(long x, long y) { return (4611686018427387905L) > x - y; }
    static long t406(long x) { return x * (-9223372036854775808L); }
    static long t407(long x) { return x / (-9223372036854775808L); }
    static long t408(long x) { return x % (-9223372036854775808L); }
    static long t409(long x) { return (x & 0xffffL) / (-9223372036854775808L) + (x & 0xffffL) % (-9223372036854775808L); }
    static boolean t410(long x) { return x + (-9223372036854775808L) == 5L; }
    static boolean t411(long x) { return (x & (-9223372036854775808L)) == (-9223372036854775808L); }
    static boolean t412(long x, long y) { return (-9223372036854775808L) > x - y; }
    static long t413(long x) { return x * (6700417L); }
    static long t414(long x) { return x / (6700417L); }
    static long t415(long x) { return x % (6700417L); }
    static long t416(long x) { return (x & 0xffffL) / (6700417L) + (x & 0xffffL) % (6700417L); }
    static boolean t417(long x) { return x + (6700417L) == 5L; }
    static boolean t418(long x) { return (x & (6700417L)) == (6700417L); }
    static boolean t419(long x, long y) { return (6700417L) > x - y; }
    static long t420(long x) { return (x << 1) << 1; }
    static long t421(long x) { return (x << 1) >> 1; }
    static long t422(long x) { return (x << 1) >>> 1; }
    static long t423(long x) { return (x >> 1) << 1; }
    static long t424(long x) { return (x >> 1) >> 1; }
    static long t425(long x) { return (x >> 1) >>> 1; }
    static long t426(long x) { return (x >>> 1) << 1; }
    static long t427(long x) { return (x >>> 1) >> 1; }
    static long t428(long x) { return (x >>> 1) >>> 1; }
    static long t429(long x) { return ((x + 77) << 1) + ((x & 0xff0) >> 1) + ((x & -256) >>> 1) + ((x & 0xffffff) << 1); }
    static long t430(long x) { return ((x >> 1) & 0xff) ^ ((x >>> 1) & 0xffff); }
    static long t431(long x) { return (x << 3) << 5; }
    static long t432(long x) { return (x << 3) >> 5; }
    static long t433(long x) { return (x << 3) >>> 5; }
    static long t434(long x) { return (x >> 3) << 5; }
    static long t435(long x) { return (x >> 3) >> 5; }
    static long t436(long x) { return (x >> 3) >>> 5; }
    static long t437(long x) { return (x >>> 3) << 5; }
    static long t438(long x) { return (x >>> 3) >> 5; }
    static long t439(long x) { return (x >>> 3) >>> 5; }
    static long t440(long x) { return ((x + 77) << 3) + ((x & 0xff0) >> 5) + ((x & -256) >>> 3) + ((x & 0xffffff) << 5); }
    static long t441(long x) { return ((x >> 3) & 0xff) ^ ((x >>> 5) & 0xffff); }
    static long t442(long x) { return (x << 5) << 3; }
    static long t443(long x) { return (x << 5) >> 3; }
    static long t444(long x) { return (x << 5) >>> 3; }
    static long t445(long x) { return (x >> 5) << 3; }
    static long t446(long x) { return (x >> 5) >> 3; }
    static long t447(long x) { return (x >> 5) >>> 3; }
    static long t448(long x) { return (x >>> 5) << 3; }
    static long t449(long x) { return (x >>> 5) >> 3; }
    static long t450(long x) { return (x >>> 5) >>> 3; }
    static long t451(long x) { return ((x + 77) << 5) + ((x & 0xff0) >> 3) + ((x & -256) >>> 5) + ((x & 0xffffff) << 3); }
    static long t452(long x) { return ((x >> 5) & 0xff) ^ ((x >>> 3) & 0xffff); }
    static long t453(long x) { return (x << 24) << 24; }
    static long t454(long x) { return (x << 24) >> 24; }
    static long t455(long x) { return (x << 24) >>> 24; }
    static long t456(long x) { return (x >> 24) << 24; }
    static long t457(long x) { return (x >> 24) >> 24; }
    static long t458(long x) { return (x >> 24) >>> 24; }
    static long t459(long x) { return (x >>> 24) << 24; }
    static long t460(long x) { return (x >>> 24) >> 24; }
    static long t461(long x) { return (x >>> 24) >>> 24; }
    static long t462(long x) { return ((x + 77) << 24) + ((x & 0xff0) >> 24) + ((x & -256) >>> 24) + ((x & 0xffffff) << 24); }
    static long t463(long x) { return ((x >> 24) & 0xff) ^ ((x >>> 24) & 0xffff); }
    static long t464(long x) { return (x << 16) << 24; }
    static long t465(long x) { return (x << 16) >> 24; }
    static long t466(long x) { return (x << 16) >>> 24; }
    static long t467(long x) { return (x >> 16) << 24; }
    static long t468(long x) { return (x >> 16) >> 24; }
    static long t469(long x) { return (x >> 16) >>> 24; }
    static long t470(long x) { return (x >>> 16) << 24; }
    static long t471(long x) { return (x >>> 16) >> 24; }
    static long t472(long x) { return (x >>> 16) >>> 24; }
    static long t473(long x) { return ((x + 77) << 16) + ((x & 0xff0) >> 24) + ((x & -256) >>> 16) + ((x & 0xffffff) << 24); }
    static long t474(long x) { return ((x >> 16) & 0xff) ^ ((x >>> 24) & 0xffff); }
    static long t475(long x) { return (x << 31) << 31; }
    static long t476(long x) { return (x << 31) >> 31; }
    static long t477(long x) { return (x << 31) >>> 31; }
    static long t478(long x) { return (x >> 31) << 31; }
    static long t479(long x) { return (x >> 31) >> 31; }
    static long t480(long x) { return (x >> 31) >>> 31; }
    static long t481(long x) { return (x >>> 31) << 31; }
    static long t482(long x) { return (x >>> 31) >> 31; }
    static long t483(long x) { return (x >>> 31) >>> 31; }
    static long t484(long x) { return ((x + 77) << 31) + ((x & 0xff0) >> 31) + ((x & -256) >>> 31) + ((x & 0xffffff) << 31); }
    static long t485(long x) { return ((x >> 31) & 0xff) ^ ((x >>> 31) & 0xffff); }
    static long t486(long x) { return (x << 8) << 60; }
    static long t487(long x) { return (x << 8) >> 60; }
    static long t488(long x) { return (x << 8) >>> 60; }
    static long t489(long x) { return (x >> 8) << 60; }
    static long t490(long x) { return (x >> 8) >> 60; }
    static long t491(long x) { return (x >> 8) >>> 60; }
    static long t492(long x) { return (x >>> 8) << 60; }
    static long t493(long x) { return (x >>> 8) >> 60; }
    static long t494(long x) { return (x >>> 8) >>> 60; }
    static long t495(long x) { return ((x + 77) << 8) + ((x & 0xff0) >> 60) + ((x & -256) >>> 8) + ((x & 0xffffff) << 60); }
    static long t496(long x) { return ((x >> 8) & 0xff) ^ ((x >>> 60) & 0xffff); }
    static long t497(long x) { return (x << 33) << 2; }
    static long t498(long x) { return (x << 33) >> 2; }
    static long t499(long x) { return (x << 33) >>> 2; }
    static long t500(long x) { return (x >> 33) << 2; }
    static long t501(long x) { return (x >> 33) >> 2; }
    static long t502(long x) { return (x >> 33) >>> 2; }
    static long t503(long x) { return (x >>> 33) << 2; }
    static long t504(long x) { return (x >>> 33) >> 2; }
    static long t505(long x) { return (x >>> 33) >>> 2; }
    static long t506(long x) { return ((x + 77) << 33) + ((x & 0xff0) >> 2) + ((x & -256) >>> 33) + ((x & 0xffffff) << 2); }
    static long t507(long x) { return ((x >> 33) & 0xff) ^ ((x >>> 2) & 0xffff); }
    static long t508(long x, long y) { return x + 1 + 2 + y + 3; }
    static long t509(long x, long y) { return (x + 5) + (y + 6); }
    static long t510(long x, long y) { return (x - y) + y; }
    static long t511(long x, long y) { return x + (y - x); }
    static long t512(long x, long y) { return (x + y) - y; }
    static long t513(long x, long y) { return (x + y) - x; }
    static long t514(long x, long y) { return 0 - (0 - x); }
    static long t515(long x, long y) { return x - (x + y); }
    static long t516(long x, long y) { return (x + 3) - (y + 4); }
    static long t517(long x, long y) { return 10 - (x + 4); }
    static long t518(long x, long y) { return (10 - x) + 5; }
    static long t519(long x, long y) { return (10 - x) + y; }
    static long t520(long x, long y) { return 0 - (x - y); }
    static long t521(long x, long y) { return x - (y - 9); }
    static long t522(long x, long y) { return x * y + x * 3; }
    static long t523(long x, long y) { return x * y - y * 5; }
    static long t524(long x, long y) { return (x + y) - (y + 7 * x); }
    static long t525(long x, long y) { return 0 - (x >> 63); }
    static long t526(long x, long y) { return x & y & x; }
    static long t527(long x, long y) { return (x | 3) | 4; }
    static long t528(long x, long y) { return (x ^ 5) ^ y ^ 5; }
    static long t529(long x, long y) { return x ^ x; }
    static long t530(long x, long y) { return x - x; }
    static long t531(long x, long y) { return (x & 0xff) & 0xf; }
    static long t532(long x, long y) { return -(-x); }
    static long t533(long x, long y) { return ~(~x); }
    static long t534(long x, long y) { return (x - y) + (y + x); }
    static long t535(long x, long y) { return x * 2 * 3 * y * 5; }
    static long t536(long x, long y) { return (x & 7) & 255; }
    static long t537(long x, long y) { return x - 1 - y - 1; }
    static boolean t538(long x, long y) { return x + Long.MIN_VALUE < y + Long.MIN_VALUE; }
    static boolean t539(long x) { return x + Long.MIN_VALUE < 100; }
    static boolean t540(long x) { return 9 < x; }
    static int t541(long x, long y) { int r = 0; if (x < y) r = 1; else r = 2; return r * 3; }
    static boolean t542(long x) { return (x & 15) < 16; }
    static int t543(long x, long y) { boolean a = x < y, b = y < 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t544(long x, long y) { return x + Long.MIN_VALUE <= y + Long.MIN_VALUE; }
    static boolean t545(long x) { return x + Long.MIN_VALUE <= 100; }
    static boolean t546(long x) { return 9 <= x; }
    static int t547(long x, long y) { int r = 0; if (x <= y) r = 1; else r = 2; return r * 3; }
    static boolean t548(long x) { return (x & 15) <= 16; }
    static int t549(long x, long y) { boolean a = x <= y, b = y <= 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t550(long x, long y) { return x + Long.MIN_VALUE > y + Long.MIN_VALUE; }
    static boolean t551(long x) { return x + Long.MIN_VALUE > 100; }
    static boolean t552(long x) { return 9 > x; }
    static int t553(long x, long y) { int r = 0; if (x > y) r = 1; else r = 2; return r * 3; }
    static boolean t554(long x) { return (x & 15) > 16; }
    static int t555(long x, long y) { boolean a = x > y, b = y > 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t556(long x, long y) { return x + Long.MIN_VALUE >= y + Long.MIN_VALUE; }
    static boolean t557(long x) { return x + Long.MIN_VALUE >= 100; }
    static boolean t558(long x) { return 9 >= x; }
    static int t559(long x, long y) { int r = 0; if (x >= y) r = 1; else r = 2; return r * 3; }
    static boolean t560(long x) { return (x & 15) >= 16; }
    static int t561(long x, long y) { boolean a = x >= y, b = y >= 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t562(long x, long y) { return x + Long.MIN_VALUE == y + Long.MIN_VALUE; }
    static boolean t563(long x) { return x + Long.MIN_VALUE == 100; }
    static boolean t564(long x) { return 9 == x; }
    static int t565(long x, long y) { int r = 0; if (x == y) r = 1; else r = 2; return r * 3; }
    static boolean t566(long x) { return (x & 15) == 16; }
    static int t567(long x, long y) { boolean a = x == y, b = y == 3; return a == b ? 5 : a ? 6 : 7; }
    static boolean t568(long x, long y) { return x + Long.MIN_VALUE != y + Long.MIN_VALUE; }
    static boolean t569(long x) { return x + Long.MIN_VALUE != 100; }
    static boolean t570(long x) { return 9 != x; }
    static int t571(long x, long y) { int r = 0; if (x != y) r = 1; else r = 2; return r * 3; }
    static boolean t572(long x) { return (x & 15) != 16; }
    static int t573(long x, long y) { boolean a = x != y, b = y != 3; return a == b ? 5 : a ? 6 : 7; }
    static int t574(float x, float y) { if (x < y) return 1; return 2; }
    static int t575(float x, float y) { if (!(x < y)) return 1; return 2; }
    static boolean t576(float x) { return 1 < x; }
    static int t577(float x, float y) { if (x <= y) return 1; return 2; }
    static int t578(float x, float y) { if (!(x <= y)) return 1; return 2; }
    static boolean t579(float x) { return 1 <= x; }
    static int t580(float x, float y) { if (x > y) return 1; return 2; }
    static int t581(float x, float y) { if (!(x > y)) return 1; return 2; }
    static boolean t582(float x) { return 1 > x; }
    static int t583(float x, float y) { if (x >= y) return 1; return 2; }
    static int t584(float x, float y) { if (!(x >= y)) return 1; return 2; }
    static boolean t585(float x) { return 1 >= x; }
    static int t586(float x, float y) { if (x == y) return 1; return 2; }
    static int t587(float x, float y) { if (!(x == y)) return 1; return 2; }
    static boolean t588(float x) { return 1 == x; }
    static int t589(float x, float y) { if (x != y) return 1; return 2; }
    static int t590(float x, float y) { if (!(x != y)) return 1; return 2; }
    static boolean t591(float x) { return 1 != x; }
    static float t592(float x, float y) { return x / 4; }
    static float t593(float x, float y) { return x / 3; }
    static float t594(float x, float y) { return -(-x); }
    static float t595(float x, float y) { return x * 1 + 0; }
    static float t596(float x, float y) { return x - x; }
    static float t597(float x, float y) { return 0 - x; }
    static float t598(float x, float y) { return -x; }
    static float t599(float x, float y) { return x % y; }
    static float t600(float x, float y) { return x + y - y; }
    static int t601(float x, float y) { return (int) x; }
    static long t602(float x, float y) { return (long) x; }
    static float t603(float x, float y) { return (float) x; }
    static double t604(float x, float y) { return (double) x; }
    static int t605(float x, float y) { return (int) (long) x; }
    static int t606(float x, float y) { return (byte) x + (char) x + (short) x; }
    static int t607(double x, double y) { if (x < y) return 1; return 2; }
    static int t608(double x, double y) { if (!(x < y)) return 1; return 2; }
    static boolean t609(double x) { return 1 < x; }
    static int t610(double x, double y) { if (x <= y) return 1; return 2; }
    static int t611(double x, double y) { if (!(x <= y)) return 1; return 2; }
    static boolean t612(double x) { return 1 <= x; }
    static int t613(double x, double y) { if (x > y) return 1; return 2; }
    static int t614(double x, double y) { if (!(x > y)) return 1; return 2; }
    static boolean t615(double x) { return 1 > x; }
    static int t616(double x, double y) { if (x >= y) return 1; return 2; }
    static int t617(double x, double y) { if (!(x >= y)) return 1; return 2; }
    static boolean t618(double x) { return 1 >= x; }
    static int t619(double x, double y) { if (x == y) return 1; return 2; }
    static int t620(double x, double y) { if (!(x == y)) return 1; return 2; }
    static boolean t621(double x) { return 1 == x; }
    static int t622(double x, double y) { if (x != y) return 1; return 2; }
    static int t623(double x, double y) { if (!(x != y)) return 1; return 2; }
    static boolean t624(double x) { return 1 != x; }
    static double t625(double x, double y) { return x / 4; }
    static double t626(double x, double y) { return x / 3; }
    static double t627(double x, double y) { return -(-x); }
    static double t628(double x, double y) { return x * 1 + 0; }
    static double t629(double x, double y) { return x - x; }
    static double t630(double x, double y) { return 0 - x; }
    static double t631(double x, double y) { return -x; }
    static double t632(double x, double y) { return x % y; }
    static double t633(double x, double y) { return x + y - y; }
    static int t634(double x, double y) { return (int) x; }
    static long t635(double x, double y) { return (long) x; }
    static float t636(double x, double y) { return (float) x; }
    static double t637(double x, double y) { return (double) x; }
    static int t638(double x, double y) { return (int) (long) x; }
    static int t639(double x, double y) { return (byte) x + (char) x + (short) x; }
    static int t640(long x, long y) { return (int) (x + y); }
    static int t641(long x) { return (int) (x & 0xff00ff); }
    static int t642(int x) { return (int) (long) x; }
    static int t643(int x) { return (int) (double) x; }
    static int t644(int x) { return (int) (float) x; }
    static int t645(long x) { return (byte) x * (short) x + (char) x; }
    static long t646(int x) { return (long) x * x + (x & 0xffffffffL); }
    static byte t647(int x) { return (byte) (x + 1); }
    static char t648(int x) { return (char) (x - 1); }
    static short t649(int x) { return (short) (x * 3); }
    static boolean t650(boolean x, boolean y) { return x ^ y & !x; }
    static int t651(int x, int y) { return x / y; }
    static int t652(int x, int y) { return x % y; }
    static long t653(long x, long y) { return x / y; }
    static long t654(long x, long y) { return x % y; }
    static int t655(int x, int y) { int r = 0; for (int i = 1; i < 9; i++) r += x / i % 3 + y / (i | 1); return r; }
    static int t656(int x) { switch (x) { case 0: return 5; case 1: return 7; case 2: return 5; case 7: case 100: return 9; default: return -1; } }
    static int t657(int x) { int r = 1; switch (x & 3) { case 0: r = 2; case 1: r *= 3; break; case 3: r = 8; } return r; }
    static int t658(int x) { switch (x) { case Integer.MIN_VALUE: return 1; case Integer.MAX_VALUE: return 2; case -1: return 3; } return 4; }
    static int t659(int n) { int s = 0; for (int i = 0; i < (n & 63); i++) s += i * i; return s; }
    static long t660(int n, long k) { long s = k; for (int i = n & 15; i > 0; i--) for (int j = 0; j < i; j++) { if ((s & 1) == 0) s = s * 3 + j; else s >>= 1; } return s; }
    static int t661(int n, int m) { int s = 0; outer: for (int i = 0; i < 20; i++) { for (int j = i; j < 20; j++) { if (i * j == (n & 127)) break outer; if ((j & 3) == (m & 3)) continue outer; s += j; } s ^= i; } return s; }
    static double t662(int n, double x) { double s = 0; int i = n & 31; do { s += x / (i + 1); x = -x; } while (--i > 0); return s; }
    static int t663(int n) { int a = 0, b = 1; for (int i = 0; i < (n & 31); i++) { int t = a + b; a = b; b = t; } return a; }
    static int t664(int x, int y) { int s = 0; while (y != 0 && s < 50) { int t = x % y; x = y; y = t; s++; } return x + s; }
    static long t665(long x, double d, float f, int i) { return x + (long) d + (long) f + i; }
    static int t666(int x, int y) { int a = 1, b = 2, c = 3; for (int i = 0; i < (x & 7); i++) { int t = a; a = b; b = c; c = t; if (i == (y & 7)) a += 10; } return a * 100 + b * 10 + c; }
    static int t667(int x) { return x / x + x % x * 3; }
    static long t668(long x) { return x / x - x % x; }
    static int t669(int n, int k) { int s = 0, i = k & 3; while (true) { int y = s ^ i; if (y == 1000) return -5; if (i >= (n & 31)) break; s += y * 3 + i; i++; } return s + i; }
    static int t670(int n, int k) { int s = k, i = 0; for (; s != 77 && i < (n & 63); i += 3) { s = s * 5 + i; if ((s & 64) != 0) continue; s ^= i; } return s * 31 + i; }
    static long t671(long x, int n) { int i = n & 15; long a = x, b = 1; while (a != b && i > 0) { long t = a; a = b + i; b = t; i--; } return a * 7 + b + i; }
}
