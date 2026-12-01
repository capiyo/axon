# Authentication setup (superseded)

Axon now uses Firebase Authentication with Google as the sign-in provider, reusing
the temporary Funspot Firebase project. The old direct Google Identity Services
flow described in earlier versions of this document has been replaced.

Follow [Funspot Firebase reuse](FUNSPOT_FIREBASE_REUSE.md) for the current
configuration, backend verification, Storage, notification and future migration
details. MongoDB remains Axon's independent persistence authority.
