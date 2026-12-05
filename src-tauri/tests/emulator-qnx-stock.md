# Emulator QNX stock observation

The host test driver accepts `qnx-stock` for an explicit emulator serial. It compares the selected read-only installer's verified detached manifest signature to the caller's candidate signature using the existing release trust root. It requires the requested ready Android boot, existing root and Enforcing before and after observing QNX. The runner fences its own QNX process generation on both sides.

The action takes the ordinary installer device lock, preserves retained pairing and refuses stock evidence while a retained pairing requires signed removal. It reuses the stock observer's fixed helper, pending intent, readback and retirement. A host pending intent is recoverable with its original verified candidate signature. A different signature or an existing pending intent without a matching host candidate binding is insufficient for host recovery. A positive receipt requires structural absence and verified removal of the temporary helper. The original failure stays recorded independently of this baseline.

The `emulator_check` request tests keep the action closed and out of the ordinary installer. `cluster_stock_observation` tests cover a rejected alternate candidate, retry with the original, and an unrelated pending observer. Host tests exercise the proof and recovery protocol. The runner verifies boot and session ownership in live acceptance.

