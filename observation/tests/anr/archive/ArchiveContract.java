import java.lang.reflect.*;import java.nio.file.*;import android.system.*;
public final class ArchiveContract {
 static int checks;static final String NAME="anr_2026-10-12-14-28-08-388";
 static Object call(String name,Class<?>[] types,Object...args)throws Exception{Method m=Class.forName("ru.voboost.installer.observation.Main").getDeclaredMethod(name,types);m.setAccessible(true);return m.invoke(null,args);}
 static void expect(boolean b){checks++;if(!b)throw new AssertionError("check"+checks);}
 static byte[] read(String name,int limit)throws Exception{return(byte[])call("anrArchiveRead",new Class[]{String.class,StructStat.class,StructStat.class,int.class},name,Os.value(true),Os.value(false),limit);}
 static void fails(String name,int limit)throws Exception{try{read(name,limit);throw new AssertionError("accepted"+name);}catch(InvocationTargetException expected){checks++;}}
 public static void main(String[] args)throws Exception{
 Os.fixture=args[0]; byte[] data=new byte[600000];for(int i=0;i<data.length;i++)data[i]=(byte)i;Files.write(Paths.get(args[0]),data);Os.size=data.length;
 Field deadline=Class.forName("ru.voboost.installer.observation.Main").getDeclaredField("deadline");deadline.setAccessible(true);deadline.setLong(null,Long.MAX_VALUE);
 byte[] bytes=read(NAME,524288);expect(bytes.length==524288&&bytes[524287]==data[524287]);expect(Os.opens==1);
 Os.size=100;Files.write(Paths.get(args[0]),new byte[100]);expect(read(NAME,524288).length==100);
 for(int uid:new int[]{0,1000}){Os.uid=uid;expect(read(NAME,10).length==10);}for(int uid:new int[]{2000,1058}){Os.uid=uid;fails(NAME,10);}Os.uid=1000;
 for(int mode:new int[]{0120600,0040700,0100666,0100620}){Os.mode=mode;fails(NAME,10);}Os.mode=0100600;
 for(String name:new String[]{"../anr_1","anr_1/other","trace_01","anr_x","traces.txt/other","anr_1\n"})fails(name,10);
 fails(NAME,0);fails(NAME,524289);
 for(String mutation:new String[]{"directory","selection","open","after","path-after","uid-after","mode-after"}){Os.mutation=mutation;Os.stats=0;fails(NAME,10);}Os.mutation="";
 Os.size=101;fails(NAME,524288);Os.size=0;fails(NAME,10);Os.size=100;
 deadline.setLong(null,1);fails(NAME,10);deadline.setLong(null,Long.MAX_VALUE);
 for(String name:new String[]{"traces.txt",NAME,"anr_1"})expect((Boolean)call("anrArchiveName",new Class[]{String.class},name));
 String[] selected=new String[8];StructStat[] meta=new StructStat[8];int count=0;
 for(int i=0;i<20;i++){StructStat x=Os.value(false);x.st_mtime=i;count=(Integer)call("anrArchiveInsert",new Class[]{String[].class,StructStat[].class,int.class,String.class,StructStat.class},selected,meta,count,"anr_"+i,x);}
 expect(count==8&&selected[0].equals("anr_19")&&selected[7].equals("anr_12"));
 StructStat x=Os.value(false);x.st_mtime=19;count=(Integer)call("anrArchiveInsert",new Class[]{String[].class,StructStat[].class,int.class,String.class,StructStat.class},selected,meta,count,"anr_99",x);expect(selected[0].equals("anr_99"));
 System.out.println(checks+" actual archive reader and selection checks passed");}
}