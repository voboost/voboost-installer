# Native ADB command termination

A finite command waits up to its existing operation deadline for a terminal message. At the deadline it signals cancellation. The blocking Rust worker then waits only through the bounded native cleanup interval. A lost or delayed terminal yields an error and never proves a completed device action.

The accepted work item retains the existing serial supervision guard until the event owner consumes its terminal outcome. If the command future or its blocking worker returns first, the device lock remains parked with the work item. A later installer process may resume the original device journal after the prior process and transport have exited. The timeout itself does not authorize replay.

Host tests exercise a missing terminal and a successfully completed command. This contract does not assert that a device completed an interrupted command or that a native transport disconnect will release every stream without the deadline fallback.
