package android.view.accessibility;
import android.graphics.Rect;
public class AccessibilityWindowInfo {
 public static final int TYPE_APPLICATION=1, TYPE_INPUT_METHOD=2;
 public static int recycled;
 public AccessibilityNodeInfo root=new AccessibilityNodeInfo(); public Runnable onRecycle;
 public int getId(){return 12;} public int getType(){return 1;} public int getLayer(){return 0;}
 public boolean isActive(){return true;} public boolean isFocused(){return true;} public boolean isAccessibilityFocused(){return false;}
 public CharSequence getTitle(){return "fixture";} public AccessibilityNodeInfo getRoot(){return root;}
 public void getBoundsInScreen(Rect r){r.left=0;r.top=0;r.right=100;r.bottom=100;}
 public void recycle(){recycled++;if(onRecycle!=null)onRecycle.run();}
}
