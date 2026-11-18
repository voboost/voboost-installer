package android.system;
import java.io.*;
public final class Os {
 public static String fixture, mutation=""; public static int uid=1000,mode=0100600,opens,stats; public static long size;
 static FileInputStream backing;
 public static StructStat value(boolean dir){StructStat x=new StructStat();x.st_dev=1;x.st_ino=dir?2:3;x.st_uid=dir?1000:uid;x.st_mode=dir?0040700:mode;x.st_size=dir?1:size;x.st_mtime=10;x.st_ctime=11;return x;}
 public static StructStat lstat(String path)throws Exception{boolean dir=path.equals("/data/anr");if(!dir&&!path.equals("/data/anr/anr_2026-10-12-14-28-08-388"))throw new AssertionError(path); StructStat x=value(dir);if(dir&&mutation.equals("directory"))x.st_ino++; if(!dir&&mutation.equals("selection"))x.st_ino++;if(!dir&&mutation.equals("path-after")&&stats>=2)x.st_ino++;return x;}
 public static FileDescriptor open(String path,int flags,int ignored)throws Exception{if(!path.equals("/data/anr/anr_2026-10-12-14-28-08-388")||flags!=(OsConstants.O_RDONLY|OsConstants.O_NOFOLLOW|OsConstants.O_CLOEXEC))throw new AssertionError("unsafe open");opens++; backing=new FileInputStream(fixture);return backing.getFD();}
 public static StructStat fstat(FileDescriptor fd){stats++;StructStat x=value(false); if(mutation.equals("open")||(mutation.equals("after")&&stats>=2))x.st_ino++;if(stats>=2&&mutation.equals("uid-after"))x.st_uid=2000;if(stats>=2&&mutation.equals("mode-after"))x.st_mode=0100666;return x;}
}
