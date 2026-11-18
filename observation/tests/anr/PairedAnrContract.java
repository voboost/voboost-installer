import java.lang.reflect.Method;
public final class PairedAnrContract {
    static int checks;
    static Object call(String name, Class<?>[] signature, Object... args) throws Exception {
        Method method = Class.forName("ru.voboost.installer.observation.Main").getDeclaredMethod(name, signature);
        method.setAccessible(true); return method.invoke(null, args);
    }
    static void expect(boolean value) { checks++; if (!value) throw new AssertionError("check " + checks); }
    public static void main(String[] args) throws Exception {
        String navi = "com.pateonavi.naviapp", launcher = "com.qinggan.app.launcher";
        Class[] command = {byte[].class, String.class};
        Class[] trace = {String.class, int.class, String.class};
        for (String target : new String[]{navi, launcher}) {
            expect("ok".equals(call("anrCommandReason", command, (target + "\0\0").getBytes("US-ASCII"), target)));
            expect(!"ok".equals(call("anrCommandReason", command, (target + ":other\0").getBytes("US-ASCII"), target)));
            expect(!"ok".equals(call("anrCommandReason", command, (target + "\0x").getBytes("US-ASCII"), target)));
            expect(!"ok".equals(call("anrCommandReason", command, (target + "\0").getBytes("US-ASCII"), target.equals(navi) ? launcher : navi)));
            String text = "\n----- pid 2724 at 2026-10-12 15:10:25 -----\nCmd line: " + target + "\nDALVIK THREADS (12):\n\"main\" prio=5 tid=1 Blocked\n  at com.pateo.Map.ready(Map.java:12)\n----- end 2724 -----\n";
            expect((Boolean)call("anrJavaTrace", trace, text, 2724, target));
            expect(!(Boolean)call("anrJavaTrace", trace, text, 2725, target));
            expect(!(Boolean)call("anrJavaTrace", trace, text, 2724, target.equals(navi) ? launcher : navi));
        }
        for (String target : new String[]{"system_server", "com.other", "", "com.qinggan.app.launcher:worker"}) {
            expect(!"ok".equals(call("anrCommandReason", command, (target + "\0").getBytes("US-ASCII"), target)));
        }
        Class[] pair = {String.class, String.class, String.class, String.class, String.class, String.class};
        expect((Boolean)call("anrPairSame", pair, "100", "100", "200", "200", "a", "a"));
        expect(!(Boolean)call("anrPairSame", pair, "100", "101", "200", "200", "a", "a"));
        expect(!(Boolean)call("anrPairSame", pair, "100", "100", "200", "201", "a", "a"));
        expect(!(Boolean)call("anrPairSame", pair, "100", "100", "200", "200", "a", "b"));
        expect(!(Boolean)call("anrPairSame", pair, null, null, "200", "200", "a", "a"));
        expect(!(Boolean)call("anrPairSame", pair, "100", "100", null, null, "a", "a"));
        System.out.println(checks + " paired target identity checks passed");
    }
}
