package android.view.accessibility;
import java.util.*;import android.graphics.Rect;
public class AccessibilityNodeInfo {
 public Map<String,String> values=new HashMap<>(), live=new HashMap<>();public List<AccessibilityNodeInfo> children=new ArrayList<>();
 public List<AccessibilityNodeInfo> liveChildren; public static int obtained,recycled;
 public int id=12,source=4,refreshes;public boolean detached,changedIdentity;public Runnable onRefresh,onRecycle;
 public AccessibilityNodeInfo(){ for(String k:new String[]{"Text","ContentDescription","ViewIdResourceName","ClassName","PackageName"}) values.put(k,k); values.put("Enabled","true");values.put("VisibleToUser","true");live.putAll(values); }
 public static AccessibilityNodeInfo obtain(AccessibilityNodeInfo n){ obtained++; AccessibilityNodeInfo c=new AccessibilityNodeInfo();c.values=new HashMap<>(n.values);c.live=new HashMap<>(n.live);c.id=n.id;c.source=n.source;c.children=new ArrayList<>(n.children);return c;}
 public boolean refresh(){refreshes++;if(onRefresh!=null)onRefresh.run();if(detached)return false;values=new HashMap<>(live);if(liveChildren!=null)children=new ArrayList<>(liveChildren);if(changedIdentity)source++;return true;}
 public boolean equals(Object other){return other instanceof AccessibilityNodeInfo&&source==((AccessibilityNodeInfo)other).source&&id==((AccessibilityNodeInfo)other).id;}
 public int getWindowId(){return id;} public int getChildCount(){return children.size();} public AccessibilityNodeInfo getChild(int i){return children.get(i);} public void recycle(){recycled++;if(onRecycle!=null)onRecycle.run();}
 public void getBoundsInScreen(Rect r){r.left=Integer.parseInt(values.getOrDefault("left","0"));r.top=0;r.right=100;r.bottom=100;}
public CharSequence getText(){return values.get("Text");}
public CharSequence getContentDescription(){return values.get("ContentDescription");}
public String getViewIdResourceName(){return values.get("ViewIdResourceName");}
public CharSequence getClassName(){return values.get("ClassName");}
public CharSequence getPackageName(){return values.get("PackageName");}
public boolean isCheckable(){return Boolean.parseBoolean(values.get("Checkable"));}
public boolean isChecked(){return Boolean.parseBoolean(values.get("Checked"));}
public boolean isClickable(){return Boolean.parseBoolean(values.get("Clickable"));}
public boolean isEnabled(){return Boolean.parseBoolean(values.get("Enabled"));}
public boolean isFocusable(){return Boolean.parseBoolean(values.get("Focusable"));}
public boolean isFocused(){return Boolean.parseBoolean(values.get("Focused"));}
public boolean isScrollable(){return Boolean.parseBoolean(values.get("Scrollable"));}
public boolean isLongClickable(){return Boolean.parseBoolean(values.get("LongClickable"));}
public boolean isPassword(){return Boolean.parseBoolean(values.get("Password"));}
public boolean isSelected(){return Boolean.parseBoolean(values.get("Selected"));}
public boolean isVisibleToUser(){return Boolean.parseBoolean(values.get("VisibleToUser"));}
}