# Security

## Versions

Only the [latest release](https://github.com/semi-system/SemiProxy/releases/latest) gets fixes. Please check whether the problem is still there with it.

## Reporting a problem

**Please do not open a public issue, discussion or pull request about it.** Tell us privately: on GitHub under **Security**, then [**Report a vulnerability**](https://github.com/semi-system/SemiProxy/security/advisories/new).

It helps to know:

- the version and the system;
- how to reproduce it, and what somebody gains by it, from where: a website, a server, another computer in the network, another program, an AI, or a project file;
- an example, if you have one. Leave out real cookies, tokens, keys and the data of sites that are not yours.

You hear from us within **7 days**, and within **30 days** what we think of it and, if it is confirmed, how it will be fixed. The fix comes out together with an advisory that names you, unless you would rather not be named. Please wait for it before you tell others.

## What counts

Whatever lets somebody

- run code, or read or change files, through a request, a response, a WebSocket message or a project file;
- get the private key of the certificate authority, or the token for AI access;
- use the AI access without the token, or from a website;
- make an AI send requests outside of the scope, or get a hidden value out to another site;
- crash SemiProxy, or fill the memory, with what a server or a browser sends.

## What is known

These are described and are not vulnerabilities. A way in which one of them is weaker than described does count.

- **Project files protect nothing.** An `.spx` is encrypted with a key that is part of the program and the same for all, so everybody with SemiProxy can open it. It has the cookies and tokens of the sites you visited.
- What is hidden from an AI is guessed from names and shapes, so some secrets can still get through.
- The password of an upstream proxy and the token for AI access are in the settings of your user account, and not encrypted.
- SemiProxy speaks with servers whose certificate is wrong or whose TLS is old, on purpose, and shows it in the history.
- A listener on all addresses can be used by everybody in the network. SemiProxy asks before that.
- The programs for Windows are signed with a certificate of our own, so Windows does not know the publisher.

Vulnerabilities that you find *with* SemiProxy belong to the makers of the site or program that you tested.
