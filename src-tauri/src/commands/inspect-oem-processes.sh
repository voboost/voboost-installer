printf '\noem-target-processes:\n'
oem_inventory=$(ps -A -o PID,NAME 2>&1)
oem_inventory_status=$?
oem_inventory_bytes=$(printf '%s' "$oem_inventory" | wc -c)
if test "$oem_inventory_status" -eq 0 && test "$oem_inventory_bytes" -le 131072; then
    printf 'inventoryStatus=complete\n%s\ninventoryEnd=complete\n' "$oem_inventory"
else
    printf 'inventoryStatus=unavailable\nexitCode=%s\nbytes=%s\ninventoryEnd=unavailable\n' "$oem_inventory_status" "$oem_inventory_bytes"
fi
unset oem_inventory oem_inventory_status oem_inventory_bytes
