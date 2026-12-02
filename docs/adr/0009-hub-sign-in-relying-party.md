# 0009. The hub signs people in through OIDC and keeps its own sessions

- Status: Proposed

## Context

A team hub admits people one device at a time: a device pairs, an admin approves it with a role, and
the device keeps a long-lived token in `config.json`. That works for a few people. A company with an
identity provider wants people to sign in with the account they already have, to get a role from the
groups the provider already keeps, and to lose access to the hub when they leave the company. The
hub runs on the company network, and the provider will only send people back to an address it knows.

## Decision

The hub is the OpenID Connect relying party. It is the one client registered at each provider, runs
the authorization code flow with PKCE against it, and checks the ID token itself: a fixed list of
signature algorithms, the key from the provider's JWKS, issuer, audience, authorized party, expiry
and nonce. Apps and `berth` never talk to the provider. They start a sign-in at the hub with their
own PKCE challenge and a loopback redirect address, and trade the one-time hub code for a session.

After a sign-in the hub issues its own opaque tokens: a short access token and a refresh token that
rotates on every use. It stores only their SHA-256 hashes, ends a session whose old refresh token
comes back after a short grace, and keeps no provider token. Revoking a member or a session takes
effect at the next request, and an open event stream closes at its next check.

A person on the hub is keyed to a provider identity by the pair (issuer, subject). Email is shown,
never used to match: linking a second identity to a member is an explicit act of the member who is
already signed in, and an identity belongs to one member only.

## Alternatives

- Pass the provider's tokens through to the hub. Every hub request would depend on the provider's
  token lifetime and format, revocation on the hub would not exist, and each provider differs.
- Let the desktop app be the OIDC client. Every app would need the client secret, or each provider
  would need a public client registered for every redirect address, and the hub would still have to
  trust what the app says.
- Match people by email. Simple, but a provider that lets users set their own email, or a reused
  address, would hand one person's hub access to another.
- A signed JWT as the hub's own token. It saves a database lookup, but a revoked member would keep
  access until the token expires, and the hub already reads the database on every request.

## Consequences

- One provider registration per hub, with `<public_url>/auth/callback` as its redirect URI. A hub
  that serves plain HTTP accepts providers only on a loopback `public_url`.
- The hub gains tables for identities and sessions; paired devices keep working beside them.
- A daemon stores and refreshes a hub session instead of a device token, which is a change to the
  daemon and the protocol between app and daemon, released separately.
- Providers that put groups somewhere unusual need a claim name in the configuration, and a role
  set by an admin by hand is not overwritten by group rules.
