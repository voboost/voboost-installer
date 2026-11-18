import java.io.ByteArrayOutputStream;
import ru.voboost.installer.observation.Xml;
import ru.voboost.installer.observation.WindowMetadata;

/** Synthetic host contract data; no Android observation or ownership claim. */
public final class Fixture {
    private static void attr(Xml xml, String key, Object value) throws Exception { xml.attribute(null, key, String.valueOf(value)); }
    private static void window(Xml xml, int id, int type, int layer, String packageName, boolean focused, boolean available) throws Exception {
        xml.startTag(null, "window");
        attr(xml, "id", id); attr(xml, "type", type); attr(xml, "layer", layer);
        attr(xml, "active", focused); attr(xml, "input-focused", focused);
        attr(xml, "accessibility-focused", false); attr(xml, "bounds", "[0,0][1920,720]");
        attr(xml, "title", ""); attr(xml, "root-status", available ? "available" : "unavailable");
        attr(xml, "root-package", available ? packageName : "");
        if (available) {
            xml.startTag(null, "node");
            attr(xml, "index", 0); attr(xml, "window-id", id);
            attr(xml, "text", type == 2 ? "A & B" : "");
            attr(xml, "resource-id", packageName + ":id/root");
            attr(xml, "class", "android.widget.FrameLayout"); attr(xml, "package", packageName);
            attr(xml, "content-desc", ""); attr(xml, "checkable", false); attr(xml, "checked", false);
            attr(xml, "clickable", false); attr(xml, "enabled", true); attr(xml, "focusable", focused);
            attr(xml, "focused", focused); attr(xml, "scrollable", false); attr(xml, "long-clickable", false);
            attr(xml, "password", false); attr(xml, "selected", false); attr(xml, "visible-to-user", true);
            attr(xml, "bounds", "[0,0][1920,720]"); xml.endTag(null, "node");
        }
        xml.endTag(null, "window");
    }
    private static void metadata() {
        for (int type : new int[] {-1, 1, 2, 3, 4, 5}) if (!WindowMetadata.supportedType(type)) throw new AssertionError("supported AOSP type");
        for (int type : new int[] {Integer.MIN_VALUE, -2, 0, 6, Integer.MAX_VALUE}) if (WindowMetadata.supportedType(type)) throw new AssertionError("unsupported type accepted");
        for (int layer : new int[] {Integer.MIN_VALUE, -10000, -1, 0, Integer.MAX_VALUE}) {
            WindowMetadata first = new WindowMetadata(17, -1, layer, false, false, false, "[0,0][1920,720]", "", false, "");
            WindowMetadata same = new WindowMetadata(17, -1, layer, false, false, false, "[0,0][1920,720]", "", false, "");
            if (!first.equals(same)) throw new AssertionError("signed metadata unstable");
            WindowMetadata changed = new WindowMetadata(17, -1, layer == 0 ? 1 : 0, false, false, false, "[0,0][1920,720]", "", false, "");
            if (first.equals(changed)) throw new AssertionError("signed layer drift ignored");
        }
        WindowMetadata stable = new WindowMetadata(17, 1, 2, true, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation");
        WindowMetadata same = new WindowMetadata(17, 1, 2, true, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation");
        if (!stable.equals(same) || stable.hashCode() != same.hashCode()) throw new AssertionError("stable metadata");
        if (!stable.gestureFocus(1, "fixture.navigation", "[0,0][1920,720]", "title|:data") || stable.gestureFocus(3, "fixture.navigation", "[0,0][1920,720]", "title|:data")
                || stable.gestureFocus(1, "com.qinggan.app.music", "[0,0][1920,720]", "title|:data")) throw new AssertionError("gesture focus identity");
        if (!WindowMetadata.gestureFresh(100, 10100, 0) || !WindowMetadata.gestureFresh(100, 10101, 0)
                || WindowMetadata.gestureFresh(100, 99, 0) || WindowMetadata.gestureFresh(100, 101, 1)) throw new AssertionError("gesture snapshot/display freshness");
        WindowMetadata[] changes = {
            new WindowMetadata(18, 1, 2, true, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 2, 2, true, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 3, true, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 2, false, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 2, true, false, false, "[0,0][1920,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 2, true, true, true, "[0,0][1920,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 2, true, true, false, "[0,0][1000,720]", "title|:data", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 2, true, true, false, "[0,0][1920,720]", "other", true, "fixture.navigation"),
            new WindowMetadata(17, 1, 2, true, true, false, "[0,0][1920,720]", "title|:data", false, ""),
            new WindowMetadata(17, 1, 2, true, true, false, "[0,0][1920,720]", "title|:data", true, "fixture.foreign"),
        };
        for (WindowMetadata change : changes) if (stable.equals(change)) throw new AssertionError("metadata drift");
    }
    public static void main(String[] args) throws Exception {
        metadata();
        if (args.length > 0) {
            Xml invalid = new Xml(new ByteArrayOutputStream()); invalid.startTag(null, "node");
            String value = args[0].equals("control") ? String.valueOf((char) 0)
                : args[0].equals("surrogate") ? String.valueOf((char) 0xd800) : new String(new char[16385]);
            invalid.attribute(null, "text", value); throw new AssertionError("invalid XML accepted");
        }
        ByteArrayOutputStream bytes = new ByteArrayOutputStream(); Xml xml = new Xml(bytes);
        xml.startTag(null, "ui-snapshot");
        attr(xml, "schema", "voboost-ui-windows-v1"); attr(xml, "sdk", 28);
        attr(xml, "scope", "default-display"); attr(xml, "scope-basis", "aosp28-default-window-observer");
        attr(xml, "capture-start-uptime-ms", 123); attr(xml, "capture-end-uptime-ms", 145);
        attr(xml, "window-metadata-stable", true); xml.startTag(null, "display"); attr(xml, "id", 0);
        window(xml, 17, 1, 2, "fixture.navigation", true, true);
        window(xml, 18, 2, 3, "fixture.ime", false, true);
        window(xml, 19, 3, 4, "fixture.navbar", false, true);
        window(xml, 20, 1, 1, "fixture.launcher", false, true);
        window(xml, 21, 3, 0, "", false, false);
        xml.endTag(null, "display"); xml.endTag(null, "ui-snapshot"); xml.flush();
        System.out.print("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"); System.out.write(bytes.toByteArray()); System.out.print("\n");
    }
}
