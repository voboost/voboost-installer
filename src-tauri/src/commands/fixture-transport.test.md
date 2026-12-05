# Emulator fixture transport

The host test driver admits only the known fixture package and filename pairs and checks the retained APK bytes before sending them. After emulator, root and Enforcing admission, the driver streams those exact bytes to Android Package Manager with an explicit byte count, package name and replacement disabled. Removal uses the same selected transport and admits only a known fixture package. The installed product exposes neither command.

A package-manager error, lost reply or partial transfer leaves disposition unresolved until an independent observation proves the result. The runner requires a successful command receipt and observes package presence or absence in the same Android boot. It preserves the original record on uncertainty.

The Rust host tests check command construction and APK admission. The runtime check installs a fixture on the selected emulator, verifies that a duplicate install is refused, and confirms the package has been removed.
