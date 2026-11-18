import java.lang.reflect.*;
import java.util.*;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
public class CleanupFixture {
 static Class<?> owner;
 static Field field(String n)throws Exception{Field f=owner.getDeclaredField(n);f.setAccessible(true);return f;}
 public static void main(String[] args)throws Exception{
  owner=Class.forName("ru.voboost.installer.observation.Main");
  Class<?> window=Class.forName(owner.getName()+"$Window"), observation=Class.forName(owner.getName()+"$Preflight"), gesture=Class.forName(owner.getName()+"$Gesture");
  Constructor<?> create=window.getDeclaredConstructor(AccessibilityWindowInfo.class);create.setAccessible(true);
  Method clean=owner.getDeclaredMethod("recycleCapture",List.class,List.class,List.class,List.class,List.class);clean.setAccessible(true);
  Method run=owner.getDeclaredMethod("observeThenGesture",observation,gesture);run.setAccessible(true);
  for(int failure=-1;failure<10;failure++){
   SystemClock.now=0;field("deadline").setLong(null,1000);AccessibilityNodeInfo.recycled=0;AccessibilityWindowInfo.recycled=0;
   List<AccessibilityNodeInfo> first=new ArrayList<>(),second=new ArrayList<>();List<Object> fresh=new ArrayList<>(),after=new ArrayList<>(),before=new ArrayList<>();
   int[] attempted=new int[10],reads={0},dispatches={0};
   for(int i=0;i<7;i++){
    final int slot=i,failed=failure;AccessibilityNodeInfo n=new AccessibilityNodeInfo();
    n.onRecycle=()->{attempted[slot]++;if(slot==failed)throw new IllegalStateException("recycle-node");};
    if(i<2)first.add(n);else if(i<4)second.add(n);else{
     final int infoSlot=i+3;AccessibilityWindowInfo info=new AccessibilityWindowInfo();info.root=n;
     info.onRecycle=()->{attempted[infoSlot]++;if(infoSlot==failed)throw new IllegalStateException("recycle-window");};
     (i==4?fresh:i==5?after:before).add(create.newInstance(info));
    }
   }
   Object observed=Proxy.newProxyInstance(owner.getClassLoader(),new Class<?>[]{observation},(proxy,method,values)->{
    reads[0]++;field("stage").set(null,"nodes-fresh");field("reason").set(null,"node-anchor-drift");
    try{clean.invoke(null,first,second,fresh,after,before);}catch(InvocationTargetException e){throw e.getCause();}
    throw new IllegalStateException("original-node-drift");
   });
   Object action=Proxy.newProxyInstance(owner.getClassLoader(),new Class<?>[]{gesture},(proxy,method,values)->{dispatches[0]++;return null;});
   if(failure<0){clean.invoke(null,first,second,fresh,after,before);}
   else{
    try{run.invoke(null,observed,action);throw new AssertionError("cleanup failure accepted");}
    catch(InvocationTargetException e){if(!(e.getCause() instanceof IllegalStateException))throw e;}
    if(reads[0]!=1||dispatches[0]!=0||!field("stage").get(null).equals("preflight-recycle")||!field("reason").get(null).equals("preflight-recycle"))throw new AssertionError("cleanup retried");
   }
   for(int calls:attempted)if(calls!=1)throw new AssertionError("reference skipped or repeated");
   if(AccessibilityNodeInfo.recycled!=7||AccessibilityWindowInfo.recycled!=3)throw new AssertionError("missing recycle");
  }
  System.out.println("11 actual capture-cleanup fault scenarios passed");
 }
}
