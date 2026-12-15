#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Public-release sanitization audit for MCP-Prism.

Scans:
  1. every git-tracked file at HEAD (``git ls-files -z``; content read from HEAD);
  2. every commit message and unified diff in ``<base>..HEAD``
     (default base: ``origin/main``; override with ``--base <ref>``);
  3. optionally staged/unstaged diffs and untracked files (``--include-worktree``).

Built-in rules are generic only -- no personal hostnames, users or subnets are
hard-coded here. Personal deny strings belong in an out-of-repo file passed via
``--extra-deny-file`` (one literal per line; blank lines / ``#`` comments are
ignored; matching is case-insensitive substring matching; the matched text is
redacted in reports and the deny file is never committed).

Built-in rules:
  * RFC 1918 private IPv4 (10/8, 172.16/12, 192.168/16) and CGNAT 100.64/10.
    Allowed documentation placeholders: 192.168.1.0/24 (and RFC 5737 TEST-NET
    ranges, which are not RFC 1918 anyway). Loopback 127.0.0.0/8 and 0.0.0.0 are
    not flagged.
  * Non-generic absolute paths: /home/<user> (allows user/runner/example),
    /mnt/<disk> (allows dots placeholders and single-letter WSL drives),
    C:\\Users\\<user> (allows user/runner/example/username/public/default).
  * Credential shapes: sk-, pk-, the prism_{admin,client}_ token prefixes,
    ghp_, github_pat_, PEM private-key headers, 56-char hex tokens, and
    obvious password/token/api-key literal assignments with
    non-placeholder values.
  * Strict mode additionally enables shorter token thresholds, Authorization
    Bearer literals, AWS access key ids, Google API keys and Slack tokens.

Reports are always sanitized: a matched value is masked (first 4 chars) and no
raw secret is printed. With ``--strict`` any hit exits 1; zero hits exits 0 and
prints ``PASS: 0 hits``. Without ``--strict`` hits are warnings (exit 0).

Usage:
  python3 scripts/public_release_audit.py --strict
  python3 scripts/public_release_audit.py --strict --repo /path/to/repo
  python3 scripts/public_release_audit.py --strict --base origin/main
  python3 scripts/public_release_audit.py --strict \\
      --extra-deny-file /path/outside/repo/prism-public-deny.txt
  python3 scripts/public_release_audit.py --include-worktree --json
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Iterable, Optional

# ---------------------------------------------------------------------------
# Console encoding (Windows consoles default to GBK; keep output UTF-8 safe)
# ---------------------------------------------------------------------------
if hasattr(sys.stdout, "reconfigure"):
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

TOOL_VERSION = "1.0.0"
MASK_KEEP = 4
SNIPPET_WIDTH = 200


class AuditError(RuntimeError):
    """Fatal invocation / git error (exit code 2)."""


# ---------------------------------------------------------------------------
# Masking helpers
# ---------------------------------------------------------------------------
def mask_value(value: str, keep: int = MASK_KEEP) -> str:
    """Mask a matched value, keeping at most ``keep`` leading characters."""
    value = value.strip()
    if not value:
        return "***"
    if len(value) <= keep:
        return "*" * len(value)
    return value[:keep] + "***"


def _clean_line(line: str) -> str:
    """Make a snippet printable: strip CR, replace control chars/tabs."""
    line = line.rstrip("\r\n")
    out = []
    for ch in line:
        if ch == "\t":
            out.append(" ")
        elif ord(ch) < 32 or ord(ch) == 127:
            out.append(" ")
        else:
            out.append(ch)
    return "".join(out)


@dataclass
class RawMatch:
    start: int
    end: int
    raw: str
    rule: str
    redact: bool = False  # True => show <redacted> instead of a masked value


def _merge_spans(matches: list[RawMatch]) -> list[tuple[int, int, bool]]:
    spans = sorted((m.start, m.end, m.redact) for m in matches)
    merged: list[tuple[int, int, bool]] = []
    for start, end, redact in spans:
        if end <= start:
            continue
        if merged and start <= merged[-1][1]:
            ps, pe, pr = merged[-1]
            merged[-1] = (ps, max(pe, end), pr or redact)
        else:
            merged.append((start, end, redact))
    return merged


def build_snippet(line: str, matches: list[RawMatch], focus: RawMatch) -> str:
    """Mask every matched span on the line, then window around ``focus``."""
    line = _clean_line(line)
    merged = _merge_spans([m for m in matches if m.end <= len(line)])
    parts: list[str] = []
    out_len = 0
    focus_out: Optional[tuple[int, int]] = None
    pos = 0
    for start, end, redact in merged:
        start = max(start, pos)
        if end <= start:
            continue
        chunk = line[pos:start]
        parts.append(chunk)
        out_len += len(chunk)
        raw = line[start:end]
        rep = "<redacted>" if redact else mask_value(raw)
        if start <= focus.start < end:
            focus_out = (out_len, out_len + len(rep))
        parts.append(rep)
        out_len += len(rep)
        pos = end
    parts.append(line[pos:])
    masked = "".join(parts).strip()
    if len(masked) <= SNIPPET_WIDTH:
        return masked
    if focus_out is None:
        focus_out = (0, min(80, len(masked)))
    center = (focus_out[0] + focus_out[1]) // 2
    start = max(0, min(len(masked) - SNIPPET_WIDTH, center - SNIPPET_WIDTH // 2))
    frag = masked[start : start + SNIPPET_WIDTH]
    prefix = "…" if start > 0 else ""
    suffix = "…" if start + SNIPPET_WIDTH < len(masked) else ""
    return prefix + frag + suffix


# ---------------------------------------------------------------------------
# Built-in generic rules
# ---------------------------------------------------------------------------
PLACEHOLDER_ALLOWED = {
    "user",
    "runner",
    "example",
    "username",
    "public",
    "default",
}

PLACEHOLDER_HINTS = (
    "example",
    "placeholder",
    "replace",
    "change-me",
    "changeme",
    "your-",
    "your_",
    "your",
    "redacted",
    "masked",
    "dummy",
    "sample",
    "fake",
    "test-token",
    "test_token",
    "testtoken",
    "xxxx",
    "xxx",
    "none",
    "null",
    "required",
    "optional",
    "empty",
    "unset",
    "changethis",
    "change_me",
)

PLACEHOLDER_RE = re.compile(r"^[xX*._\-]+$")


def _is_placeholder(value: str) -> bool:
    low = value.lower()
    if low in {"true", "false", "none", "null", "unset", "empty"}:
        return True
    if PLACEHOLDER_RE.match(value):
        return True
    if value.isdigit():
        return True
    if len(set(low)) <= 1:
        return True
    for hint in PLACEHOLDER_HINTS:
        if hint in low:
            return True
    if value.startswith(("<", "$", "{", "%", "{{")):
        return True
    if value.startswith("-") or value.endswith("-"):
        return True
    return False


# --- IPv4 ------------------------------------------------------------------
IPV4_RE = re.compile(r"(?<![\d.])(?:\d{1,3}\.){3}\d{1,3}(?![\d.])")


def _classify_private_ip(ip: str) -> Optional[str]:
    parts = ip.split(".")
    if len(parts) != 4:
        return None
    try:
        octets = [int(p) for p in parts]
    except ValueError:
        return None
    if any(p < 0 or p > 255 for p in octets):
        return None
    a, b, c, _d = octets
    # Explicit documentation prefix allowed by SPEC: 192.168.1.0/24.
    if a == 192 and b == 168 and c == 1:
        return None
    # RFC 5737 TEST-NET ranges are not private ranges; nothing to allow here.
    if a == 10:
        return "rfc1918-private-ip"
    if a == 172 and 16 <= b <= 31:
        return "rfc1918-private-ip"
    if a == 192 and b == 168:
        return "rfc1918-private-ip"
    if a == 100 and 64 <= b <= 127:
        return "cgnat-private-ip"
    return None


def _find_private_ips(line: str) -> Iterable[tuple[int, int, str, str]]:
    for m in IPV4_RE.finditer(line):
        rule = _classify_private_ip(m.group(0))
        if rule:
            yield m.start(), m.end(), m.group(0), rule


# --- Paths -----------------------------------------------------------------
HOME_RE = re.compile(r"(?<![\w./$-])/home/([A-Za-z0-9._-]+)")
MNT_RE = re.compile(r"(?<![\w./$-])/mnt/([A-Za-z0-9._-]+)")
WIN_USERS_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9])[A-Za-z]:[\\/]+Users[\\/]+([A-Za-z0-9._-]+)"
)


def _find_home_paths(line: str) -> Iterable[tuple[int, int, str, str]]:
    for m in HOME_RE.finditer(line):
        user = m.group(1)
        if user.lower() in PLACEHOLDER_ALLOWED:
            continue
        yield m.start(), m.end(), m.group(0), "absolute-path-home"


def _find_mnt_paths(line: str) -> Iterable[tuple[int, int, str, str]]:
    for m in MNT_RE.finditer(line):
        disk = m.group(1)
        if all(ch == "." for ch in disk):
            continue  # /mnt/... placeholder in prose
        if re.fullmatch(r"[A-Za-z]", disk):
            continue  # generic WSL drive mount (/mnt/c, /mnt/d)
        if disk.lower() in PLACEHOLDER_ALLOWED:
            continue
        yield m.start(), m.end(), m.group(0), "absolute-path-mnt"


def _find_win_user_paths(line: str) -> Iterable[tuple[int, int, str, str]]:
    for m in WIN_USERS_RE.finditer(line):
        user = m.group(1)
        if user.lower() in PLACEHOLDER_ALLOWED:
            continue
        yield m.start(), m.end(), m.group(0), "absolute-path-windows-user"


# --- Credentials -----------------------------------------------------------
# The prism_* prefixes are always flagged as a shape (even in format tests /
# placeholders) so operators decide whether the occurrence is acceptable.
PRISM_PREFIX_RE = re.compile(r"prism_(?:admin|client)_")
PRIVATE_KEY_RE = re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----")
HEX56_RE = re.compile(r"(?<![0-9A-Fa-f])[0-9a-fA-F]{56}(?![0-9A-Fa-f])")


def _cred_finder(regex: re.Pattern, rule: str, group: int = 0):
    def finder(line: str) -> Iterable[tuple[int, int, str, str]]:
        for m in regex.finditer(line):
            try:
                start, end = m.span(group)
            except IndexError:
                start, end = m.span()
            if start < 0:
                start, end = m.span()
            if end > start:
                yield start, end, m.group(group) if group else m.group(0), rule

    return finder


def _sk_finder(strict: bool):
    min_len = 8 if strict else 16
    regex = re.compile(r"(?<![A-Za-z0-9_-])(?:sk|pk)-[A-Za-z0-9_-]{%d,}" % min_len)
    return _cred_finder(regex, "credential-sk-pk")


def _ghp_finder(strict: bool):
    min_len = 16 if strict else 20
    regex = re.compile(r"(?<![A-Za-z0-9_])ghp_[A-Za-z0-9]{%d,}" % min_len)
    return _cred_finder(regex, "credential-ghp")


def _github_pat_finder(strict: bool):
    min_len = 20 if strict else 30
    regex = re.compile(
        r"(?<![A-Za-z0-9_])github_pat_[A-Za-z0-9_]{%d,}" % min_len
    )
    return _cred_finder(regex, "credential-github-pat")


# Literal secret assignment: PASSWORD=..., token=..., API_KEY=..., etc.
# The key must END with a secret-ish suffix (so `tokens`, `token_label`,
# `secret_cipher`, `TOKEN_KEY` do not match) and the value must look like an
# actual literal secret (quoted or unquoted), not a code expression / type.
# Only the value group is reported (so the snippet keeps the key context).
SECRET_ASSIGN_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9_])"
    r"([A-Za-z0-9_]*(?:PASSWORD|PASSWD|SECRET|TOKEN|AUTH_?TOKEN|CLIENT_?SECRET"
    r"|(?:API|ACCESS|PRIVATE|ENCRYPTION|SECRET)_?KEY))"
    r"(\s*[:=]\s*)"
    r"([\"']?)"
    r"([A-Za-z0-9._~+/=!@%^&:-]{12,})"
)

BEARER_RE = re.compile(
    r"(?i)\bAuthorization\b\s*[:=]\s*[\"']?\s*Bearer\s+([A-Za-z0-9._~+/=-]{16,})"
)


def _looks_like_secret(value: str) -> bool:
    """Heuristic: random-looking literal vs. identifier/type/code expression."""
    if not value:
        return False
    if re.fullmatch(r"[0-9a-fA-F_=+/-]+", value) and len(value) >= 16:
        # hex / base64ish and long enough
        return len(value) >= 20 or any(ch.isdigit() for ch in value)
    if value.startswith(("sk-", "pk-", "ghp_", "github_pat_", "prism_")):
        return True
    has_digit = any(ch.isdigit() for ch in value)
    has_alpha = any(ch.isalpha() for ch in value)
    has_upper = any(ch.isupper() for ch in value)
    has_lower = any(ch.islower() for ch in value)
    if has_digit and has_alpha:
        return True
    if has_upper and has_lower and len(value) >= 16:
        return True
    return False


def _find_secret_assignments(line: str) -> Iterable[tuple[int, int, str, str]]:
    for m in SECRET_ASSIGN_RE.finditer(line):
        key, sep, quote, value = m.group(1), m.group(2), m.group(3), m.group(4)
        if _is_placeholder(value):
            continue
        if not _looks_like_secret(value):
            continue
        # Unquoted values: accept `KEY=value` env/query style, but reject
        # lowercase code assignments such as `let token = create_token(...)`.
        if not quote:
            if not (sep.strip() == "=" or re.fullmatch(r"[A-Z][A-Z0-9_]*", key)):
                continue
            if not (any(ch.isdigit() for ch in value) or value.startswith(("sk-", "pk-", "ghp_", "github_pat_", "prism_"))):
                continue
        yield m.start(4), m.end(4), value, "credential-assignment"


def _find_bearer_literals(line: str) -> Iterable[tuple[int, int, str, str]]:
    for m in BEARER_RE.finditer(line):
        value = m.group(1)
        if _is_placeholder(value):
            continue
        yield m.start(1), m.end(1), value, "credential-bearer-literal"


# Strict-only extras.
AWS_KEY_RE = re.compile(r"(?<![A-Z0-9])(?:AKIA|ASIA)[0-9A-Z]{16}(?![A-Z0-9])")
GOOGLE_KEY_RE = re.compile(
    r"(?<![A-Za-z0-9_-])AIza[0-9A-Za-z_-]{35}(?![A-Za-z0-9_-])"
)
SLACK_TOKEN_RE = re.compile(r"(?<![A-Za-z0-9_-])xox[baprs]-[0-9A-Za-z-]{10,}")


# Rule collection: (rule_name, finder, strict_only)
Finder = Callable[[str], Iterable[tuple[int, int, str, str]]]


def build_finders(strict: bool) -> list[tuple[str, Finder, bool]]:
    finders: list[tuple[str, Finder, bool]] = [
        ("rfc1918-private-ip", _find_private_ips, False),
        ("cgnat-private-ip", _find_private_ips, False),
        ("absolute-path-home", _find_home_paths, False),
        ("absolute-path-mnt", _find_mnt_paths, False),
        ("absolute-path-windows-user", _find_win_user_paths, False),
        ("credential-prefix-prism", _cred_finder(PRISM_PREFIX_RE, "credential-prefix-prism"), False),
        ("credential-private-key", _cred_finder(PRIVATE_KEY_RE, "credential-private-key"), False),
        ("credential-hex56", _cred_finder(HEX56_RE, "credential-hex56"), False),
        ("credential-sk-pk", _sk_finder(strict), False),
        ("credential-ghp", _ghp_finder(strict), False),
        ("credential-github-pat", _github_pat_finder(strict), False),
        ("credential-assignment", _find_secret_assignments, False),
        ("credential-bearer-literal", _find_bearer_literals, True),
        ("aws-access-key-id", _cred_finder(AWS_KEY_RE, "aws-access-key-id"), True),
        ("google-api-key", _cred_finder(GOOGLE_KEY_RE, "google-api-key"), True),
        ("slack-token", _cred_finder(SLACK_TOKEN_RE, "slack-token"), True),
    ]
    return finders


# Rules that are "specific" credentials; a generic assignment overlapping one of
# these is dropped to avoid duplicate reporting of the same value.
SPECIFIC_CRED_RULES = {
    "credential-prefix-prism",
    "credential-private-key",
    "credential-hex56",
    "credential-sk-pk",
    "credential-ghp",
    "credential-github-pat",
    "aws-access-key-id",
    "google-api-key",
    "slack-token",
    "credential-bearer-literal",
}


# ---------------------------------------------------------------------------
# Audit engine
# ---------------------------------------------------------------------------
@dataclass
class Hit:
    group: str
    rule: str
    file: str
    line: int
    snippet: str
    match: str
    commit: Optional[str] = None

    def to_dict(self) -> dict:
        d = {
            "group": self.group,
            "rule": self.rule,
            "file": self.file,
            "line": self.line,
            "snippet": self.snippet,
            "match": self.match,
        }
        if self.commit:
            d["commit"] = self.commit
        return d


@dataclass
class ExtraDenyEntry:
    lineno: int
    text: str
    regex: re.Pattern


@dataclass
class AuditResult:
    repo: str
    head: str
    base: Optional[str]
    base_commit: Optional[str]
    strict: bool
    include_worktree: bool
    commits: int
    tracked_files: int
    binary_files: int
    extra_deny_entries: int
    notes: list[str] = field(default_factory=list)
    hits: list[Hit] = field(default_factory=list)

    def summary(self) -> dict:
        by_group: dict[str, int] = {}
        by_rule: dict[str, int] = {}
        for h in self.hits:
            by_group[h.group] = by_group.get(h.group, 0) + 1
            by_rule[h.rule] = by_rule.get(h.rule, 0) + 1
        return {"total": len(self.hits), "by_group": by_group, "by_rule": by_rule}


class Auditor:
    GROUP_ORDER = [
        "tracked-files",
        "commit-message",
        "commit-diff",
        "worktree-staged",
        "worktree-unstaged",
        "worktree-untracked",
    ]

    def __init__(
        self,
        repo: Path,
        *,
        strict: bool,
        base: Optional[str],
        extra_deny: list[ExtraDenyEntry],
        include_worktree: bool,
    ) -> None:
        self.repo = repo
        self.strict = strict
        self.base_arg = base
        self.extra_deny = extra_deny
        self.include_worktree = include_worktree
        self.finders = build_finders(strict)
        self.hits: list[Hit] = []
        self.notes: list[str] = []
        self._seen: set[tuple] = set()

    # -- git helpers --------------------------------------------------------
    def git(self, *args: str, check: bool = True) -> subprocess.CompletedProcess:
        cmd = [
            "git",
            "-C",
            str(self.repo),
            "-c",
            "core.quotepath=false",
            *args,
        ]
        try:
            proc = subprocess.run(cmd, capture_output=True)
        except FileNotFoundError as exc:  # pragma: no cover
            raise AuditError("git executable not found on PATH") from exc
        if check and proc.returncode != 0:
            err = proc.stderr.decode("utf-8", "replace").strip()
            raise AuditError(f"git {' '.join(args)} failed: {err}")
        return proc

    # -- matching -----------------------------------------------------------
    def _raw_matches(self, line: str) -> list[RawMatch]:
        matches: list[RawMatch] = []
        for rule_name, finder, strict_only in self.finders:
            if strict_only and not self.strict:
                continue
            for start, end, raw, rule in finder(line):
                # A finder may yield its own rule (IP rules share one finder).
                if rule_name in ("rfc1918-private-ip", "cgnat-private-ip"):
                    if rule != rule_name:
                        continue
                elif rule != rule_name:
                    rule = rule_name
                matches.append(RawMatch(start, end, raw, rule))
        for entry in self.extra_deny:
            for m in entry.regex.finditer(line):
                if m.end() > m.start():
                    matches.append(
                        RawMatch(
                            m.start(),
                            m.end(),
                            m.group(0),
                            f"extra-deny[L{entry.lineno}]",
                            redact=True,
                        )
                    )
        if not matches:
            return []
        # Drop generic credential-assignment matches that overlap a specific
        # credential rule match on the same line (avoid duplicate hits).
        specific = [m for m in matches if m.rule in SPECIFIC_CRED_RULES]
        filtered: list[RawMatch] = []
        for m in matches:
            if m.rule == "credential-assignment" and any(
                s.start < m.end and m.start < s.end for s in specific
            ):
                continue
            filtered.append(m)
        # Deduplicate identical (span, rule) matches.
        dedup: list[RawMatch] = []
        seen: set[tuple[int, int, str]] = set()
        for m in filtered:
            key = (m.start, m.end, m.rule)
            if key in seen:
                continue
            seen.add(key)
            dedup.append(m)
        return dedup

    def scan_text(
        self,
        text: str,
        *,
        group: str,
        file: str,
        commit: Optional[str] = None,
        line_offset: int = 0,
    ) -> None:
        for idx, line in enumerate(text.splitlines(), start=1 + line_offset):
            line = line.rstrip("\r")
            matches = self._raw_matches(line)
            if not matches:
                continue
            for m in matches:
                snippet = build_snippet(line, matches, m)
                masked_match = "<redacted>" if m.redact else mask_value(m.raw)
                dedupe_key = (group, commit or "", file, idx, m.rule, m.raw)
                if dedupe_key in self._seen:
                    continue
                self._seen.add(dedupe_key)
                self.hits.append(
                    Hit(
                        group=group,
                        rule=m.rule,
                        file=file,
                        line=idx,
                        snippet=snippet,
                        match=masked_match,
                        commit=commit,
                    )
                )

    def scan_encoded(
        self,
        data: bytes,
        *,
        group: str,
        file: str,
        commit: Optional[str] = None,
    ) -> bool:
        """Scan bytes; returns True when the file looked binary."""
        binary = b"\x00" in data[:8192]
        if binary:
            # Keep scanning raw bytes as latin-1 text so credentials or deny
            # strings hidden in binaries are not silently missed.
            text = data.decode("latin-1", "replace")
            self.scan_text(text, group=group, file=file, commit=commit)
        else:
            text = data.decode("utf-8", "replace")
            self.scan_text(text, group=group, file=file, commit=commit)
        return binary

    # -- git object helpers -------------------------------------------------
    def _decode_paths(self, raw: bytes) -> list[str]:
        out = []
        for part in raw.split(b"\x00"):
            if part:
                out.append(part.decode("utf-8", "replace"))
        return out

    def _scan_file_path(self, path: str, group: str) -> None:
        matches = self._raw_matches(path)
        if not matches:
            return
        for m in matches:
            key = (group, "", path, 0, m.rule, m.raw)
            if key in self._seen:
                continue
            self._seen.add(key)
            self.hits.append(
                Hit(
                    group=group,
                    rule=m.rule,
                    file=path,
                    line=0,
                    snippet=build_snippet(path, matches, m),
                    match="<redacted>" if m.redact else mask_value(m.raw),
                )
            )

    # -- scanning passes ----------------------------------------------------
    def scan_tracked_head(self) -> tuple[int, int]:
        lsfiles = self.git("ls-files", "-z")
        paths = self._decode_paths(lsfiles.stdout)
        binary_count = 0
        for path in paths:
            self._scan_file_path(path, "tracked-files")
            proc = self.git("show", f"HEAD:{path}", check=False)
            if proc.returncode != 0:
                self.notes.append(f"cannot read HEAD:{path} (skipped content)")
                continue
            data = proc.stdout
            if len(data) > 2 * 1024 * 1024:
                self.notes.append(
                    f"large tracked file scanned in full: {path} ({len(data)} bytes)"
                )
            if self.scan_encoded(data, group="tracked-files", file=path):
                binary_count += 1
        return len(paths), binary_count

    def resolve_base(self) -> Optional[tuple[str, str]]:
        """Return (base_label, base_commit_sha) or None when history can't be scanned."""
        if self.base_arg:
            proc = self.git("rev-parse", "--verify", f"{self.base_arg}^{{commit}}", check=False)
            if proc.returncode != 0:
                raise AuditError(f"cannot resolve --base ref: {self.base_arg}")
            return self.base_arg, proc.stdout.decode().strip()
        proc = self.git("rev-parse", "--verify", "refs/remotes/origin/main^{commit}", check=False)
        if proc.returncode == 0:
            return "origin/main", proc.stdout.decode().strip()
        return None

    def scan_history(self, base_label: str, base_commit: str) -> int:
        rev = self.git("rev-list", "--reverse", f"{base_commit}..HEAD")
        shas = [line.strip() for line in rev.stdout.decode().splitlines() if line.strip()]
        for sha in shas:
            short = sha[:10]
            msg = self.git("show", "-s", "--format=%B", sha).stdout.decode("utf-8", "replace")
            self.scan_text(msg, group="commit-message", file="<commit-message>", commit=short)
            patch = self.git(
                "show",
                "--format=",
                "--patch",
                "--no-color",
                "--no-ext-diff",
                "--find-renames",
                "-U0",
                "-m",
                sha,
            ).stdout.decode("utf-8", "replace")
            self._scan_patch(patch, group="commit-diff", commit=short)
            self._scan_file_path(short + ":<commit>", "commit-diff")
        return len(shas)

    # -- unified diff parsing ----------------------------------------------
    HUNK_RE = re.compile(
        r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@"
    )

    @staticmethod
    def _strip_patch_path(path: str) -> str:
        path = path.strip()
        if path.startswith("a/") or path.startswith("b/"):
            return path[2:]
        return path

    def _scan_patch(self, patch: str, *, group: str, commit: Optional[str]) -> None:
        current_path: Optional[str] = None
        old_path: Optional[str] = None
        new_path: Optional[str] = None
        old_line = 0
        new_line = 0
        in_hunk = False
        for raw in patch.splitlines():
            raw = raw.rstrip("\r")
            if raw.startswith("diff --git "):
                current_path = None
                old_path = None
                new_path = None
                in_hunk = False
                continue
            if raw.startswith("--- "):
                val = raw[4:].strip()
                old_path = None if val == "/dev/null" else self._strip_patch_path(val)
                in_hunk = False
                continue
            if raw.startswith("+++ "):
                val = raw[4:].strip()
                new_path = None if val == "/dev/null" else self._strip_patch_path(val)
                current_path = new_path or old_path
                in_hunk = False
                continue
            if raw.startswith("@@"):
                m = self.HUNK_RE.match(raw)
                if m:
                    old_line = int(m.group(1))
                    new_line = int(m.group(3))
                    in_hunk = True
                continue
            if not in_hunk:
                continue
            if raw.startswith("+"):
                content = raw[1:]
                if current_path:
                    self.scan_text(
                        content,
                        group=group,
                        file=current_path,
                        commit=commit,
                        line_offset=new_line - 1,
                    )
                new_line += 1
            elif raw.startswith("-"):
                content = raw[1:]
                if current_path:
                    self.scan_text(
                        content,
                        group=group,
                        file=current_path,
                        commit=commit,
                        line_offset=old_line - 1,
                    )
                old_line += 1
            elif raw.startswith(" "):
                content = raw[1:]
                if current_path:
                    self.scan_text(
                        content,
                        group=group,
                        file=current_path,
                        commit=commit,
                        line_offset=new_line - 1,
                    )
                old_line += 1
                new_line += 1
            elif raw.startswith("\\"):
                continue

    # -- optional worktree --------------------------------------------------
    def scan_worktree(self) -> None:
        cached = self.git(
            "diff", "--cached", "--no-color", "--no-ext-diff", "--find-renames", "-U0"
        ).stdout.decode("utf-8", "replace")
        self._scan_patch(cached, group="worktree-staged", commit=None)
        unstaged = self.git(
            "diff", "--no-color", "--no-ext-diff", "--find-renames", "-U0"
        ).stdout.decode("utf-8", "replace")
        self._scan_patch(unstaged, group="worktree-unstaged", commit=None)
        untracked = self.git("ls-files", "--others", "--exclude-standard", "-z")
        for path in self._decode_paths(untracked.stdout):
            self._scan_file_path(path, "worktree-untracked")
            full = self.repo / path
            try:
                data = full.read_bytes()
            except OSError as exc:
                self.notes.append(f"cannot read untracked file {path}: {exc}")
                continue
            if self.scan_encoded(data, group="worktree-untracked", file=path):
                pass


# ---------------------------------------------------------------------------
# Deny file loading
# ---------------------------------------------------------------------------
def load_extra_deny(path: Path) -> list[ExtraDenyEntry]:
    try:
        text = path.read_text(encoding="utf-8-sig")
    except OSError as exc:
        raise AuditError(f"cannot read --extra-deny-file {path}: {exc}") from exc
    entries: list[ExtraDenyEntry] = []
    for lineno, raw in enumerate(text.splitlines(), start=1):
        entry = raw.strip()
        if not entry or entry.startswith("#"):
            continue
        if len(entry) < 2:
            raise AuditError(
                f"extra deny entry on line {lineno} is too short (min 2 chars)"
            )
        entries.append(
            ExtraDenyEntry(
                lineno=lineno,
                text=entry,
                regex=re.compile(re.escape(entry), re.IGNORECASE),
            )
        )
    return entries


# ---------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------
GROUP_TITLES = {
    "tracked-files": "tracked files (HEAD)",
    "commit-message": "commit messages (base..HEAD)",
    "commit-diff": "commit diffs (base..HEAD)",
    "worktree-staged": "staged worktree diff",
    "worktree-unstaged": "unstaged worktree diff",
    "worktree-untracked": "untracked worktree files",
}


def render_human(result: AuditResult) -> str:
    lines: list[str] = []
    lines.append("== MCP-Prism public-release audit ==")
    lines.append(f"repo: {result.repo}")
    lines.append(f"head: {result.head}")
    if result.base:
        extra = ""
        if result.base_commit:
            extra = f" ({result.base_commit[:10]}..HEAD, {result.commits} commit(s))"
        lines.append(f"base: {result.base}{extra}")
    else:
        lines.append("base: <unavailable> (history not scanned)")
    lines.append(f"mode: {'strict' if result.strict else 'warn'} | worktree: {result.include_worktree}")
    lines.append(
        f"tracked files: {result.tracked_files} (binary: {result.binary_files})"
        f" | extra deny entries: {result.extra_deny_entries}"
    )
    for note in result.notes:
        lines.append(f"note: {note}")
    lines.append("")

    summary = result.summary()
    for group in Auditor.GROUP_ORDER:
        group_hits = [h for h in result.hits if h.group == group]
        if not group_hits and group not in ("tracked-files", "commit-message", "commit-diff"):
            continue
        title = GROUP_TITLES.get(group, group)
        lines.append(f"-- {title}: {len(group_hits)} hit(s) --")
        for h in group_hits:
            location = f"{h.file}:{h.line}" if h.line else h.file
            if h.commit:
                location = f"{h.commit} {location}"
            lines.append(f"  {location}  [{h.rule}]  {h.snippet}")
        lines.append("")

    if summary["total"] == 0:
        lines.append("PASS: 0 hits")
    else:
        rule_bits = ", ".join(f"{k}={v}" for k, v in sorted(summary["by_rule"].items()))
        lines.append(f"hit rules: {rule_bits}")
        if result.strict:
            lines.append(f"FAIL: {summary['total']} hit(s) — strict mode exits 1")
        else:
            lines.append(f"WARN: {summary['total']} hit(s) — non-strict mode exits 0")
    return "\n".join(lines)


def render_json(result: AuditResult) -> str:
    summary = result.summary()
    passed = summary["total"] == 0
    payload = {
        "tool": "public_release_audit",
        "version": TOOL_VERSION,
        "repo": result.repo,
        "head": result.head,
        "base": result.base,
        "base_commit": result.base_commit,
        "commits": result.commits,
        "strict": result.strict,
        "include_worktree": result.include_worktree,
        "tracked_files": result.tracked_files,
        "binary_files": result.binary_files,
        "extra_deny_entries": result.extra_deny_entries,
        "notes": result.notes,
        "summary": summary,
        "hits": [h.to_dict() for h in result.hits],
        "result": "PASS" if passed else "FAIL",
        "message": "PASS: 0 hits" if passed else f"FAIL: {summary['total']} hit(s)",
        "exit_code": 0 if (passed or not result.strict) else 1,
    }
    return json.dumps(payload, ensure_ascii=False, indent=2)


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------
def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="public_release_audit.py",
        description="Audit a repository (tracked files + unpushed commit history) for public-release leaks.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=(
            "Rules are generic; personal hostnames/subnets belong in --extra-deny-file\n"
            "(one literal per line, stored outside the repository).\n"
            "Zero hits with --strict prints 'PASS: 0 hits' and exits 0."
        ),
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any hit is found (default: warn only, exit 0)",
    )
    parser.add_argument(
        "--repo",
        default=None,
        help="path to the git repository (default: current directory)",
    )
    parser.add_argument(
        "--base",
        default=None,
        help="history base ref to scan (default: origin/main)",
    )
    parser.add_argument(
        "--extra-deny-file",
        default=None,
        help="out-of-repo file with one personal deny literal per line",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="emit structured JSON instead of the human-readable report",
    )
    parser.add_argument(
        "--include-worktree",
        action="store_true",
        help="also scan staged/unstaged diffs and untracked files",
    )
    parser.add_argument(
        "--version",
        action="version",
        version=f"%(prog)s {TOOL_VERSION}",
    )
    return parser.parse_args(argv)


def main(argv: Optional[list[str]] = None) -> int:
    args = parse_args(argv if argv is not None else sys.argv[1:])
    repo = Path(args.repo or os.getcwd()).expanduser().resolve()
    try:
        if not repo.exists():
            raise AuditError(f"repository path does not exist: {repo}")
        probe = subprocess.run(
            ["git", "-C", str(repo), "rev-parse", "--show-toplevel"],
            capture_output=True,
        )
        if probe.returncode != 0:
            err = probe.stderr.decode("utf-8", "replace").strip()
            raise AuditError(f"not a git repository: {repo} ({err})")
        repo = Path(probe.stdout.decode("utf-8", "replace").strip()).resolve()

        extra_deny: list[ExtraDenyEntry] = []
        if args.extra_deny_file:
            deny_path = Path(args.extra_deny_file).expanduser().resolve()
            if not deny_path.exists():
                raise AuditError(f"--extra-deny-file not found: {deny_path}")
            extra_deny = load_extra_deny(deny_path)

        auditor = Auditor(
            repo,
            strict=args.strict,
            base=args.base,
            extra_deny=extra_deny,
            include_worktree=args.include_worktree,
        )
        head_sha = auditor.git("rev-parse", "--verify", "HEAD").stdout.decode().strip()

        base_pair = auditor.resolve_base()
        if base_pair is None:
            msg = (
                "cannot resolve default base ref origin/main; "
                "history scan skipped (pass --base <ref> to audit unpushed commits)"
            )
            if args.strict:
                raise AuditError(msg)
            auditor.notes.append(msg)
            base_label, base_commit, commits = None, None, 0
        else:
            base_label, base_commit = base_pair
            commits = auditor.scan_history(base_label, base_commit)

        tracked_files, binary_files = auditor.scan_tracked_head()
        if args.include_worktree:
            auditor.scan_worktree()

        result = AuditResult(
            repo=str(repo),
            head=head_sha[:10] if head_sha else "<unknown>",
            base=base_label,
            base_commit=base_commit,
            strict=args.strict,
            include_worktree=args.include_worktree,
            commits=commits,
            tracked_files=tracked_files,
            binary_files=binary_files,
            extra_deny_entries=len(extra_deny),
            notes=auditor.notes,
            hits=auditor.hits,
        )

        if args.json:
            print(render_json(result))
        else:
            print(render_human(result))

        if result.summary()["total"] > 0 and args.strict:
            return 1
        return 0
    except AuditError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print("ERROR: interrupted", file=sys.stderr)
        return 130


if __name__ == "__main__":
    sys.exit(main())
