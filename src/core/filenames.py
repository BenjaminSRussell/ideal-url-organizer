"""File names built from URL parts (hosts, path segments). Windows-safe; shared by organizers."""
import hashlib

_DOS_DEVICES = {'con', 'prn', 'aux', 'nul'} | {f'com{i}' for i in range(1, 10)} | {f'lpt{i}' for i in range(1, 10)}


def safe_filename(name: str, max_length: int = 200) -> str:
        """
        Create a safe filename from a path segment.
        Handles extremely long paths by truncating and adding hash.

        Args:
            name: The path segment
            max_length: Maximum filename length (default 200, well under OS limit of 255)

        Returns:
            Safe filename string
        """
        # Sanitize special characters: control characters and characters Windows forbids in file names
        # (a NUL in a URL path used to make the save fail), and Windows device names (con, nul, ...)
        safe_name = ''.join(
            '_' if (ord(c) < 32 or ord(c) == 127 or c in '\\/:*?"|.') else c
            for c in name.replace('<', '').replace('>', '')
        )
        if safe_name.lower() in _DOS_DEVICES:
            safe_name = '_' + safe_name

        # If within limit, return as-is
        if len(safe_name) <= max_length:
            return safe_name + '.jsonl'

        # For very long names, truncate and add hash for uniqueness
        hash_suffix = hashlib.md5(name.encode()).hexdigest()[:8]
        truncated = safe_name[:max_length-9]  # Leave room for hash and underscore
        return f"{truncated}_{hash_suffix}.jsonl"
