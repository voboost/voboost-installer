import java.lang.reflect.Method;
import java.nio.file.*;
/** Actual compiled production Main methods, host data only; no Android/device acceptance claim. */
public final class AnrContract {
 public static void main(String[] args) throws Exception {
  Class<?> main=Class.forName("ru.voboost.installer.observation.Main");
  Method mode=main.getDeclaredMethod("anrMode",String[].class);mode.setAccessible(true);
  for(String[] row:new String[][]{{},{"other"},{"anr-server-stack","2451"},{"anr-server-stack","/data/anr/traces.txt"}})
   if((Boolean)mode.invoke(null,(Object)row))throw new AssertionError("open mode");
  if(!(Boolean)mode.invoke(null,(Object)new String[]{"anr-server-stack"}))throw new AssertionError("closed mode");
  Method command=main.getDeclaredMethod("anrCommandReason",byte[].class);command.setAccessible(true);
  byte[] exact="com.pateonavi.naviapp\0".getBytes("US-ASCII");
  for(byte[] row:new byte[][]{exact,java.util.Arrays.copyOf(exact,exact.length+100)})
   if(!"ok".equals(command.invoke(null,(Object)row)))throw new AssertionError("valid Android9 NUL padding rejected");
  for(String row:new String[]{"", "com.pateonavi.naviapp", "com.pateonavi.naviapp.extra\0", "other\0", "com.pateonavi.naviapp\0--extra", "com.pateonavi.naviapp\0other\0"})
   if("ok".equals(command.invoke(null,(Object)row.getBytes("US-ASCII"))))throw new AssertionError("foreign argv accepted");
  Method stat=main.getDeclaredMethod("anrStartTime",String.class,int.class);stat.setAccessible(true);
  String suffix="S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 12345 20";
  if(!"12345".equals(stat.invoke(null,"2451 (name ) with spaces) "+suffix,2451)))throw new AssertionError("field22");
  for(String row:new String[]{"1 (wrong) "+suffix,"2451 (bad) S 1","2451 (bad) "+suffix.replace("12345","oops")})
   if(stat.invoke(null,row,2451)!=null)throw new AssertionError("invalid stat");
  Method read=main.getDeclaredMethod("anrRead",java.io.File.class,int.class);read.setAccessible(true);
  Path file=Paths.get(args[0]);Files.write(file,new byte[8192]);
  if(((byte[])read.invoke(null,file.toFile(),8192)).length!=8192)throw new AssertionError("bound");
  try{read.invoke(null,file.toFile(),8191);throw new AssertionError("oversize accepted");}
  catch(java.lang.reflect.InvocationTargetException expected){if(!(expected.getCause() instanceof java.io.IOException))throw expected;}
  System.out.println("Actual Main closed mode, stat parsing, bounded reads: PASS");
 }
}
