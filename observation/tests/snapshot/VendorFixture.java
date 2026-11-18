import android.view.accessibility.AccessibilityNodeInfo;
import java.lang.reflect.*;import java.util.*;
public class VendorFixture {
 static String owner="com.qinggan.app.vehiclesetting"; static Method method; static String enc(String s){return Base64.getEncoder().encodeToString(s.getBytes());}
 static AccessibilityNodeInfo node(String resource){AccessibilityNodeInfo n=new AccessibilityNodeInfo();n.values.put("PackageName",owner);n.values.put("ViewIdResourceName",owner+":id/"+resource);n.values.put("ClassName","android.widget.RelativeLayout");n.live.putAll(n.values);return n;}
 public static void main(String[] ignore)throws Exception {
 method=Class.forName("ru.voboost.installer.observation.Main").getDeclaredMethod("vendorAgree",AccessibilityNodeInfo.class,String[].class);method.setAccessible(true);
 String[] args=new String[25];Arrays.fill(args,"0");args[0]="tap";args[2]=args[8]=args[22]=enc(owner);args[10]=args[17]="-1";args[23]=enc("android.widget.Button");args[6]=enc(owner+":id/disclaimer_agree");args[16]="1";
 int count=0;
 for(String kind:new String[]{"valid","foreign","wrong-resource","wrong-class","drag","repeat","duration","missing-container","duplicate-container","detached-root","detached-container","hidden-root","foreign-container","wrong-window"}) {
 AccessibilityNodeInfo root=node("view_bg"), child=node("fragment_forceev_dialog");root.children.add(child);String[] a=args.clone();
 switch(kind){case "foreign":a[2]=enc("foreign.pkg");break;case "wrong-resource":a[6]=enc(owner+":id/disclaimer_cancel");break;case "wrong-class":a[23]=enc("android.widget.TextView");break;case "drag":a[0]="drag";break;case "repeat":a[16]="2";break;case "duration":a[15]="5";break;case "missing-container":root.children.clear();break;case "duplicate-container":root.children.add(node("fragment_forceev_dialog"));break;case "detached-root":root.detached=true;break;case "detached-container":child.detached=true;break;case "hidden-root":root.live.put("VisibleToUser","false");break;case "foreign-container":child.live.put("PackageName","foreign.pkg");break;case "wrong-window":child.id=55;break;}
 boolean accepted=(Boolean)method.invoke(null,root,a);if(accepted!=kind.equals("valid"))throw new AssertionError(kind);count++;
 }System.out.println(count+" actual Main vendorAgree scenarios passed");
 }
}
