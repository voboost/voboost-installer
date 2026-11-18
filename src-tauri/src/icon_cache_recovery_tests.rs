//! Rust port of the launcher-cache recovery fixture driver: real filesystem
//! fixtures, modelled Android commands, fd-semantic stat/test/rm stubs built
//! from tests/fixtures C helpers. Mirrors the shell scripts' production
//! contracts; never ships.
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const BOOT1: &str = "11111111-1111-1111-1111-111111111111";
const BOOT2: &str = "22222222-2222-2222-2222-222222222222";

struct Driver {
    base: PathBuf,
    root: PathBuf,
    stat: PathBuf,
    fd: PathBuf,
}

impl Driver {
    fn compile(base: &Path) -> (PathBuf, PathBuf) {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let stat = base.join("fixture_stat");
        let fd = base.join("fixture_fd");
        let cc = std::env::var("CC").unwrap_or_else(|_| "xcrun".into());
        let cc = if cc == "xcrun" {
            vec![cc, "cc".into()]
        } else {
            vec![cc]
        };
        for (output, source) in [(&stat, "fixture_stat.c"), (&fd, "fixture_fd.c")] {
            let result = Command::new(&cc[0])
                .args(&cc[1..])
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror"])
                .arg(fixtures.join(source))
                .arg("-o")
                .arg(output)
                .output()
                .expect("C toolchain required for fd-semantic fixture helpers");
            assert!(
                result.status.success(),
                "cc {source} failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        (stat, fd)
    }

    fn new(base: &Path) -> Self {
        let (stat, fd) = Self::compile(base);
        Self {
            base: base.to_path_buf(),
            root: base.join("checkpoint-fixture"),
            stat,
            fd,
        }
    }

    fn icons(&self) -> PathBuf {
        self.root
            .join("data/user/0/com.qinggan.app.launcher/cache/icons")
    }
    fn zone(&self) -> PathBuf {
        self.root.join("data/voboost")
    }
    fn hook(&self) -> PathBuf {
        self.root.join("system/etc/init/voboost.rc")
    }

    fn name(&self) -> String {
        format!(".vbi1-{}.bin", "a".repeat(64))
    }

    fn setup(&self, helper: bool) -> (PathBuf, PathBuf, PathBuf) {
        if self.root.exists() {
            std::fs::remove_dir_all(&self.root).unwrap();
        }
        let icons = self.icons();
        std::fs::create_dir_all(&icons).unwrap();
        let zone_run = self.zone().join("run");
        std::fs::create_dir_all(&zone_run).unwrap();
        std::fs::set_permissions(&zone_run, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(self.root.join("data/system")).unwrap();
        std::fs::write(
            self.root.join("data/system/packages.list"),
            format!(
                "com.qinggan.app.launcher 1000 0 {}/data/user/0/com.qinggan.app.launcher platform 3003\n",
                self.root.display()
            ),
        )
        .unwrap();
        let hook = self.hook();
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "retained hook").unwrap();
        std::fs::write(self.root.join("boot"), BOOT1).unwrap();
        if helper {
            std::fs::write(self.zone().join("voboost-uninstall"), "helper placeholder").unwrap();
        }
        (icons, self.zone(), hook)
    }

    fn fd(&self) -> &'static str {
        if cfg!(target_os = "macos") {
            "/dev/fd/9"
        } else {
            "/proc/self/fd/9"
        }
    }

    /// Path-to-shell translation identical to the fixed production patches:
    /// /data/data alias preserved, other roots mapped onto the fixture tree.
    fn translate(&self, text: &str) -> String {
        let fd_marker = if cfg!(target_os = "macos") {
            "/dev/fd/9"
        } else {
            "/proc/self/fd/9"
        };
        text.replace("/data/data", "@ALIAS@")
            .replace("/data", &format!("{}/data", self.root.display()))
            .replace("@ALIAS@", &format!("{}/data/data", self.root.display()))
            .replace(
                "/system/etc/init",
                &format!("{}/system/etc/init", self.root.display()),
            )
            .replace(
                "/proc/sys/kernel/random/boot_id",
                &format!("{}/boot", self.root.display()),
            )
            .replace("/proc/self/fd/9", fd_marker)
    }

    fn run(&self, body: &str, service: &str) -> (i32, String, String) {
        self.run_extra(body, "", service)
    }

    /// `extra` is spliced verbatim between the stubs and the patched body:
    /// fixture-local shell definitions reference real host paths and must not
    /// go through the rooted translation.
    fn run_extra(&self, body: &str, extra: &str, service: &str) -> (i32, String, String) {
        let fd = self.fd();
        let prefix = format!(
            "id() {{ echo 0; }}\ngetenforce() {{ echo Permissive; }}\n\
             getprop() {{ printf '%s\\n' \"${{FIXTURE_SERVICE:-}}\"; }}\nsync() {{ :; }}\n\
             stat() {{ '{}' \"$@\"; }}\n\
             test() {{ if command test \"$1\" = '!'; then shift; if test \"$@\"; then return 1; else return 0; fi; fi; case \"$2\" in {}/*) case \"$1\" in -L|-f) '{}' \"$@\"; return $?;; esac;; esac; command test \"$@\"; }}\n\
             fd_rm() {{ case \"$*\" in *{}/*) for arg in \"$@\"; do path=$arg; done; '{}' unlink \"$path\";; *) command rm \"$@\";; esac; }}\n\
             rm() {{ fd_rm \"$@\"; }}\n",
            self.stat.display(),
            fd,
            self.fd.display(),
            fd,
            self.fd.display(),
        );
        let common = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/commands/icon-cache-recovery-common.sh"),
        )
        .unwrap();
        let script = format!(
            "{}\n{}\n{}\n{}",
            prefix,
            self.translate(&common),
            extra,
            self.translate(body)
        );
        // Clean environment: the production scripts expect POSIX tooling;
        // host PATH aliases (e.g. grep replacements) must not leak in.
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("FIXTURE_ROOT", &self.root)
            .env("FIXTURE_SERVICE", service)
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    fn prepare(&self) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/commands/icon-cache-recovery-prepare.sh"),
        )
        .unwrap()
    }
}

#[test]
fn launcher_cache_emergency_checkpoint_and_owned_namespace_recover_after_each_cut() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("build/tests")
        .join(format!("icon-cache-recovery-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let driver = Driver::new(&base);
    let mut passed = 0;

    let mut check = |case: &str, ok: bool, code: i32, stderr: &str| {
        assert!(ok, "{case}: exit={code} stderr={}", stderr.trim_end());
        passed += 1;
    };

    // Partial install without helper and empty owned namespace needs no reboot.
    let (icons, _zone, hook) = driver.setup(false);
    std::fs::remove_file(&hook).unwrap();
    std::fs::write(icons.join("stock.png"), "stock").unwrap();
    let (code, out, err) = driver.run(&driver.prepare(), "");
    check(
        "earliest empty partial no reboot",
        code == 0 && out.contains("\"needsReboot\":false") && !hook.exists(),
        code,
        &err,
    );

    // Nonempty cache without helper arms the durable pre-purge reboot fence.
    let (icons, _zone, hook) = driver.setup(false);
    let name = driver.name();
    std::fs::write(icons.join(&name), "corrupt").unwrap();
    std::fs::write(icons.join(format!("{name}.new")), b"").unwrap();
    std::fs::write(icons.join(format!("{name}.bak")), "backup").unwrap();
    std::fs::write(icons.join("stock.png"), "stock").unwrap();
    let (code, out, err) = driver.run(&driver.prepare(), "");
    check(
        "owned partial arms reboot",
        code == 0 && out.contains("\"needsReboot\":true") && !hook.exists(),
        code,
        &err,
    );

    // Crash after hook removal repeats the same checkpoint.
    let checkpoint = driver.zone().join("run/icon-cache-reboot.json");
    let before = std::fs::read(&checkpoint).unwrap();
    let (code, out, err) = driver.run(&driver.prepare(), "");
    check(
        "crash after hook removal repeats same checkpoint",
        code == 0
            && out.contains("\"needsReboot\":true")
            && std::fs::read(&checkpoint).unwrap() == before,
        code,
        &err,
    );

    // Same boot cannot purge.
    let (code, out, err) = driver.run("cache_purge_fallback", "");
    let combined = format!("{out}{err}");
    check(
        "same boot cannot purge",
        code != 0 && icons.join(&name).exists(),
        code,
        &combined,
    );

    // Fresh boot admits the retained checkpoint and purges only owned files.
    std::fs::write(driver.root.join("boot"), BOOT2).unwrap();
    let (code, _out, err) = driver.run(&driver.prepare(), "");
    check(
        "fresh boot admits retained checkpoint",
        code == 0,
        code,
        &err,
    );
    let (code, _out, err) = driver.run("cache_purge_fallback", "");
    check(
        "missing helper corrupt bak new purged stock preserved",
        code == 0
            && !icons.join(&name).exists()
            && !icons.join(format!("{name}.new")).exists()
            && !icons.join(format!("{name}.bak")).exists()
            && icons.join("stock.png").exists()
            && icons.is_dir(),
        code,
        &err,
    );

    // Foreign startup mutations fail closed.
    let checkpoint = driver.zone().join("run/icon-cache-reboot.json");
    std::fs::write(&hook, "reappeared").unwrap();
    let (code, _out, err) = driver.run(&driver.prepare(), "");
    check(
        "hook reappearance rejected",
        code != 0 && checkpoint.exists(),
        code,
        &err,
    );
    std::fs::remove_file(&hook).unwrap();
    std::fs::write(
        &checkpoint,
        "{\"schemaVersion\":1,\"priorBootId\":\"00000000-0000-0000-0000-000000000000\"}\n",
    )
    .unwrap();
    let (code, _out, err) = driver.run(&driver.prepare(), "running");
    check(
        "daemon reappearance rejected",
        code != 0 && checkpoint.exists(),
        code,
        &err,
    );
    for (case, probe) in [
        ("inject reappearance rejected", "getprop() { if test \"$1\" = init.svc.voboost-inject; then echo running; else echo stopped; fi; }"),
        ("inject service probe failure rejected", "getprop() { if test \"$1\" = init.svc.voboost-inject; then return 1; else echo stopped; fi; }"),
    ] {
        let (code, _, err) = driver.run_extra("cache_reboot_proved", probe, "");
        check(case, code != 0 && checkpoint.exists(), code, &err);
    }

    // Before-hook crash resumes from the recorded old boot, keeping authority.
    let (icons, _zone, hook) = driver.setup(true);
    let checkpoint = driver.zone().join("run/icon-cache-reboot.json");
    std::fs::write(
        &checkpoint,
        format!("{{\"schemaVersion\":1,\"priorBootId\":\"{BOOT1}\"}}"),
    )
    .unwrap();
    std::fs::set_permissions(&checkpoint, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (code, out, err) = driver.run(&driver.prepare(), "");
    check(
        "crash after checkpoint before hook removal resumes",
        code == 0
            && out.contains("\"needsReboot\":true")
            && !hook.exists()
            && driver.zone().join("voboost-uninstall").exists(),
        code,
        &err,
    );

    // Real filesystem symlink unlink never follows its destination.
    std::fs::write(driver.root.join("boot"), BOOT2).unwrap();
    let target = driver.root.join("target");
    std::fs::write(&target, "preserve").unwrap();
    std::os::unix::fs::symlink(&target, icons.join(driver.name())).unwrap();
    let (code, _out, err) = driver.run("cache_purge_fallback", "");
    check(
        "owned symlink entry only removed",
        code == 0
            && !icons.join(driver.name()).exists()
            && !icons
                .join(driver.name())
                .symlink_metadata()
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(false)
            && std::fs::read_to_string(&target).unwrap() == "preserve",
        code,
        &err,
    );

    // Directories and hard links are retained and reported unsafe.
    std::fs::create_dir(icons.join(driver.name())).unwrap();
    let (code, _out, err) = driver.run("cache_purge_fallback", "");
    check(
        "owned directory rejected",
        code != 0 && icons.join(driver.name()).is_dir(),
        code,
        &err,
    );
    std::fs::remove_dir(icons.join(driver.name())).unwrap();
    std::fs::hard_link(&target, icons.join(driver.name())).unwrap();
    let (code, _out, err) = driver.run("cache_purge_fallback", "");
    check(
        "owned hardlink rejected",
        code != 0 && target.exists(),
        code,
        &err,
    );
    std::fs::remove_file(icons.join(driver.name())).unwrap();

    // Parent replacement cannot redirect deletion to the replacement directory.
    std::fs::write(icons.join(driver.name()), "owned").unwrap();
    let icons_path = icons.clone();
    let swap = format!(
        "rm() {{ case \"$*\" in *{fd}/*) mv '{icons}' '{icons}.old'; mkdir '{icons}'; echo preserve > '{icons}/{name}';; esac; fd_rm \"$@\"; }}\n",
        fd = driver.fd(),
        icons = icons_path.display(),
        name = driver.name(),
    );
    let body = "root=/data/voboost\ncache_purge_fallback";
    let (code, _out, err) = driver.run_extra(body, &swap, "");
    check(
        "directory replacement detected anchored removal safe",
        code != 0
            && std::fs::read_to_string(icons.join(driver.name()))
                .unwrap()
                .trim()
                == "preserve",
        code,
        &err,
    );

    // Crashed partial checkpoint publication retries safely, without helper loss.
    let (_icons, _zone, _hook) = driver.setup(true);
    let temporary = driver.zone().join("run/.icon-cache-reboot.new");
    std::fs::write(&temporary, "partial").unwrap();
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (code, out, err) = driver.run(&driver.prepare(), "");
    check(
        "crash during checkpoint temporary publication resumes",
        code == 0
            && out.contains("\"needsReboot\":true")
            && !temporary.exists()
            && driver.zone().join("voboost-uninstall").exists(),
        code,
        &err,
    );

    // An existing helper is authoritative and cannot be bypassed on failure.
    std::fs::write(driver.root.join("boot"), BOOT2).unwrap();
    let icons = driver.icons();
    std::fs::write(icons.join(driver.name()), "owned").unwrap();
    let marker = driver.root.join("helper-called");
    let helper = driver.zone().join("voboost-uninstall");
    std::fs::write(
        &helper,
        format!(
            "#!/bin/sh\necho called > \"{}\"\nexit 7\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let emergency = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands/emergency-uninstall.sh"),
    )
    .unwrap();
    let start = emergency.find("if cache_empty; then").unwrap();
    let end = emergency[start..].find("# Prefer the current").unwrap() + start;
    let segment = &emergency[start..end];
    let (code, _out, err) = driver.run(&format!("root=/data/voboost\n{segment}"), "");
    check(
        "present helper failure cannot bypass to shell purge",
        code != 0 && marker.exists() && icons.join(driver.name()).exists(),
        code,
        &err,
    );
    std::fs::remove_file(icons.join(driver.name())).unwrap();
    std::fs::remove_file(&marker).unwrap();
    let (code, _out, err) = driver.run(&format!("root=/data/voboost\n{segment}"), "");
    check(
        "old helper without cache role remains compatible when namespace empty",
        code == 0 && !marker.exists(),
        code,
        &err,
    );

    // Fixed canonical alias directions are accepted; arbitrary aliases are not.
    for direction in ["aosp", "oem"] {
        let (icons, _zone, _hook) = driver.setup(true);
        std::fs::write(icons.join(driver.name()), "owned").unwrap();
        if direction == "aosp" {
            let user0 = driver.root.join("data/user/0");
            let data_data = driver.root.join("data/data");
            std::fs::rename(&user0, &data_data).unwrap();
            std::os::unix::fs::symlink(&data_data, &user0).unwrap();
        } else {
            std::os::unix::fs::symlink(
                driver.root.join("data/user/0"),
                driver.root.join("data/data"),
            )
            .unwrap();
        }
        let (code, _out, err) = driver.run(&driver.prepare(), "");
        assert_eq!(code, 0, "{direction}: {err}");
        std::fs::write(driver.root.join("boot"), BOOT2).unwrap();
        let (code, _out, err) = driver.run("cache_purge_fallback", "");
        check(
            &format!("{direction} canonical alias purge"),
            code == 0 && !icons.join(driver.name()).exists(),
            code,
            &err,
        );
    }

    // A line fragment matching the namespace is still a foreign filename.
    // Runs on the post-alias state: the retained checkpoint and fresh boot
    // stay as the last alias case left them, only the foreign entry is added.
    let icons = driver.icons();
    let foreign_name = format!("{}\nxyz", driver.name());
    std::fs::write(icons.join(&foreign_name), "foreign").unwrap();
    let (code, _out, err) = driver.run("cache_purge_fallback", "");
    check(
        "newline filename is not owned namespace",
        code == 0 && std::fs::read_to_string(icons.join(&foreign_name)).unwrap() == "foreign",
        code,
        &err,
    );

    std::fs::remove_dir_all(&driver.root).unwrap();
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(passed, 21, "recovery fixture count changed");
}
