import java.lang.reflect.Method;
import java.util.HashSet;
public final class AnrContract {
    static int checks;
    static Object call(String name, Class<?>[] signature, Object... arguments) throws Exception {
        Method method = Class.forName("ru.voboost.installer.observation.Main").getDeclaredMethod(name, signature);
        method.setAccessible(true); return method.invoke(null, arguments);
    }
    static void expect(boolean actual, boolean expected) { checks++; if (actual != expected) throw new AssertionError("check " + checks); }
    static boolean trace(String text, int pid) throws Exception { return (Boolean)call("anrJavaTrace",new Class[]{String.class,int.class},text,pid); }
    public static void main(String[] args) throws Exception {
        String text="\n----- pid 2724 at 2026-10-12 15:10:25 -----\nCmd line: com.pateonavi.naviapp\nDALVIK THREADS (12):\n\"main\" prio=5 tid=1 Blocked\n  at com.pateo.Map.ready(Map.java:12)\n----- end 2724 -----\n";
        expect(trace(text,2724),true);
        expect(trace(text,2725),false);
        expect(trace(text.replace("com.pateonavi.naviapp","com.other.app"),2724),false);
        expect(trace(text.replace("DALVIK THREADS (12)","native only"),2724),false);
        expect(trace(text.replace("\n  at ","\n native "),2724),false);
        expect(trace(text.replace("\"main\"","\"binder\""),2724),false);
        expect(trace(text.substring(0,text.length()-12),2724),false);
        expect(trace(text+text,2724),false);
        expect(trace("stale prefix"+text,2724),false);
        for(String name:new String[]{"trace_00","trace_63","trace_100"})expect((Boolean)call("anrTraceName",new Class[]{String.class},name),true);
        for(String name:new String[]{"../trace_00","trace_00/other","trace_0","trace_0000","anr_2026-10-12",".temporary0"})expect((Boolean)call("anrTraceName",new Class[]{String.class},name),false);
        HashSet<String> old=new HashSet<String>(); old.add("1:22");
        Class[] sig={HashSet.class,long.class,long.class,long.class,long.class,boolean.class};
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,1058L,512L,true),true);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,1000L,512L,true),true);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,22L,1058L,512L,true),false);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,0L,512L,true),false);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,2000L,512L,true),false);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,1058L,0L,true),false);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,1058L,524289L,true),false);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,1058L,524288L,true),true);
        expect((Boolean)call("anrTraceFresh",sig,old,1L,23L,1058L,512L,false),false);
        Class[] cmd={byte[].class};
        expect("ok".equals(call("anrCommandReason",cmd,(Object)"com.pateonavi.naviapp\0\0".getBytes("US-ASCII"))),true);
        expect("ok".equals(call("anrCommandReason",cmd,(Object)"com.pateonavi.naviapp:other\0".getBytes("US-ASCII"))),false);
        expect("ok".equals(call("anrCommandReason",cmd,(Object)"com.pateonavi.naviapp\0x".getBytes("US-ASCII"))),false);
        Class[] generation={String.class,String.class,String.class,String.class};
        expect((Boolean)call("anrGenerationSame",generation,"3193","3193","boot-a","boot-a"),true);
        expect((Boolean)call("anrGenerationSame",generation,"3193","3194","boot-a","boot-a"),false);
        expect((Boolean)call("anrGenerationSame",generation,"3193","3193","boot-a","boot-b"),false);
        expect((Boolean)call("anrGenerationSame",generation,"3193",null,"boot-a","boot-a"),false);
        expect((Boolean)call("anrGenerationSame",generation,null,null,"boot-a","boot-a"),false);
        Class stat=Class.forName("android.system.StructStat");
        Object first=stat.getDeclaredConstructor().newInstance(), second=stat.getDeclaredConstructor().newInstance();
        Class[] pair={stat,stat};
        expect((Boolean)call("anrTraceSame",pair,first,second),true);
        for(String field:new String[]{"st_dev","st_ino","st_size","st_mtime","st_ctime","st_uid","st_mode"}) {
            java.lang.reflect.Field value=stat.getField(field);
            if(value.getType()==int.class)value.setInt(second,1);else value.setLong(second,1);
            expect((Boolean)call("anrTraceSame",pair,first,second),false);
            if(value.getType()==int.class)value.setInt(second,0);else value.setLong(second,0);
        }
        System.out.println(checks+" actual staged Main predicate checks passed");
    }
}
