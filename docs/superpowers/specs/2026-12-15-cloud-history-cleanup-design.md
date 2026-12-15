# Cloud history cleanup repair

The server reported repeated WebDAV PROPFIND timeouts while uploading successfully. Its history tree contains thousands of empty generation directories, and the existing cleanup deletes owned files without deleting their empty collections. It also lists the same parent separately for each artifact.

Keep the existing seven-day policy, immutable generations, manifest commit order, and WebDAV/S3 compatibility. Reuse each directory listing while deleting manifest-owned regular files, remove a collection only after a fresh listing confirms it is empty, and never remove the synchronization root or foreign content. Retry only transient, idempotent PROPFIND reads a bounded number of times; persistent failures remain visible and retry on a later upload.

Increasing timeouts alone retains the repeated scans. Recursively deleting date directories without inspecting ownership could remove unrelated files. The selected repair fixes traversal and empty-collection handling within the existing transport.

Use isolated HTTP fixtures to prove retained snapshots and foreign entries survive, expired owned files and empty directories disappear, later cleanup stops revisiting removed directories, and transient/persistent listing errors behave correctly. Apply the patch to the exact deployed source commit for a private server build, preserving the deployed version and other changes. Back up container configuration and affected directory metadata before any server changes, and verify normal upload and cleanup after deployment.
