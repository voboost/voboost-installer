# Prefer the final receipt when a previous acceptance was interrupted.
for member in uninstall-final-report.vbc uninstall-provisional-report.vbc; do
  receipt=$selected/$member
  if test -e "$receipt" || test -L "$receipt"; then
    safe_file "$receipt" 65536 || exit 78
    exec cat "$receipt"
  fi
done
