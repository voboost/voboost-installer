package ru.voboost.installer.observation;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.ArrayDeque;

/** Bounded canonical UTF-8 serializer shared by Android capture and host fixtures. */
public final class Xml {
    private final ByteArrayOutputStream output;
    private final ArrayDeque<String> elements = new ArrayDeque<>();
    private boolean open;
    private int count;

    public Xml(ByteArrayOutputStream output) { this.output = output; }

    private void write(String value) throws IOException {
        byte[] bytes = value.getBytes("UTF-8");
        if (bytes.length > 6 * 1024 * 1024 - 1024 - count) throw new IOException("XML byte bound");
        output.write(bytes); count += bytes.length;
    }

    private void closeStart() throws IOException { if (open) { write(">"); open = false; } }

    public void startTag(String ignoredNamespace, String name) throws IOException {
        if (!name.matches("[a-z][a-z0-9-]*")) throw new IOException("invalid XML name");
        closeStart(); write("<" + name); elements.push(name); open = true;
    }

    public void attribute(String ignoredNamespace, String name, String value) throws IOException {
        if (!open || !name.matches("[a-z][a-z0-9-]*")) throw new IOException("invalid XML attribute");
        if (value.length() > 16384) throw new IOException("XML field bound");
        StringBuilder escaped = new StringBuilder();
        for (int i = 0; i < value.length();) {
            int point = value.codePointAt(i); i += Character.charCount(point);
            if (!(point == 9 || point == 10 || point == 13 || (point >= 32 && point <= 0xd7ff)
                    || (point >= 0xe000 && point <= 0xfffd) || (point >= 0x10000 && point <= 0x10ffff))) {
                throw new IOException("invalid XML character");
            }
            switch (point) {
                case '&': escaped.append("&amp;"); break;
                case '<': escaped.append("&lt;"); break;
                case '>': escaped.append("&gt;"); break;
                case '"': escaped.append("&quot;"); break;
                case 9: escaped.append("&#9;"); break;
                case 10: escaped.append("&#10;"); break;
                case 13: escaped.append("&#13;"); break;
                default: escaped.appendCodePoint(point);
            }
        }
        write(" " + name + "=\"" + escaped + "\"");
    }

    public void endTag(String ignoredNamespace, String name) throws IOException {
        if (elements.isEmpty() || !elements.pop().equals(name)) throw new IOException("unbalanced XML");
        closeStart(); write("</" + name + ">");
    }

    public void flush() throws IOException { output.flush(); }
}
