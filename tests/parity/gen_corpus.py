"""Deterministic corpus of tricky URLs -> JSONL records (urls.jsonl schema)."""
import itertools, json, random, sys

SCHEMES = ["http", "https", "HTTP://", "ftp", "file", "mailto", "javascript", "ws", "", "git+ssh", "x-y.z", "1http", "ht tp", "HtTpS"]
HOSTS = [
    "example.com", "WWW.Example.COM", "www.example.com", "sub.www.example.co.uk", "a.b.c.d.example.org",
    "localhost", "127.0.0.1", "[::1]", "[2001:db8::1]", "[fe80::1%25eth0]", "[fe80::1%eth0]", "[::ffff:1.2.3.4]",
    "[v1.fe]", "[v1]", "[1.2.3.4]", "[::1", "::1]", "[]", "münchen.de", "MÜNCHEN.DE", "bücher.example",
    "xn--mnchen-3ya.de", "例え.テスト", "пример.рф", "faß.de", "ǅ.example", "ａ.example", "ﬁle.example",
    "ex ample.com", "exa_mple.com", "-a.com", "a..b.com", "a.com.", ".a.com", "", "com", "a.b",
    "user@example.com", "user:pw@example.com", "u:p@w@example.com", "@example.com", ":@example.com",
    "example.com℀", "example.com／path", "ex‥ample.com", "tab\there.com", "new\nline.com",
    "Straße.example", "ΑΣ.example", "İstanbul.example", "ⓔⓧ.com",
]
PORTS = ["", ":80", ":443", ":8080", ":0", ":00080", ":65535", ":65536", ":99999999999999999999", ":abc", ":-1", ":+1", ": 80",
         ":٣", ":", "::", ":8080:9"]
PATHS = ["", "/", "//", "/a", "/a/", "/a//b", "/a/b/", "/a/./b/../c", "/%7Euser", "/%7euser", "/a%2Fb", "/a%2fb", "/a%20b", "/a b",
         "/a+b", "/%41%42", "/%e4%b8%ad", "/%E4%B8%AD", "/中文/路径", "/%zz", "/%", "/%4", "/a%25b", "/a%2525b", "/é", "/%c3%a9", "/%C3",
         "/%80", "/a;p=1", "/a;p=1/b", "/a/b;p=1;q=2", ";x", "/index.html", "/file.tar.gz", "/file.PHP", "/file.p%68p", "/x.toolong1",
         "/x.é", "/x.²", "/x.٣", "/x.a_b", "/x.", "/.hidden", "/a.b/c", "/a.b/c/", "/\\back\\slash", "/a#b", "/[x]", "/{x}", "/'q'", "/(p)",
         "/!$&*+,;=:@", "/~", "/\u0000", "/a\tb", "/very/" + "long/" * 60 + "end", "/" + "x" * 250, "/" + "é" * 120,
         "/courses/1", "/program/x", "/repositories/y", "/academics", "/music", "/Education/", "/entity/z", "/CATALOG.hartford.edu/"]
QUERIES = ["", "?", "?a=1", "?a=1&b=2", "?b=2&a=1", "?a=1&a=2", "?a=2&a=1", "?a", "?a=", "?=v", "?&&a=1&&", "?a=1&", "?a=b=c", "?a=%20", "?a=+",
           "?a%20b=c+d", "?%E4%B8%AD=%E6%96%87", "?a=%E4", "?a=%zz", "?a=%", "?a=é", "?é=1", "?a=1;b=2", "?utm_source=x", "?utm_source=x&a=1",
           "?a=1&utm_medium=m&fbclid=z", "?fbclid=1&gclid=2", "?_ga=1", "?catoid=20&poid=4445&returnto=1865", "?poid=1&catoid=2&hl=x",
           "?catoid=a/b", "?catoid=%2F", "?catoid=", "?hl=1&hl=2", "?ent_oid=3&coid=4", "?Z=1&z=2&A=3", "?a[]=1&a[]=2", "?q=a+b%2Bc", "?x=é%C3%A9",
           "?a=1?b=2", "?a=1#x", "?" + "k=v&" * 50, "?a=%00", "?a=\u0000"]
FRAGS = ["", "#", "#top", "#a=b", "#é", "#%20", "#a#b", "#/route?x=1"]

def gen(seed=12345, n_random=3000):
    rnd = random.Random(seed)
    urls = []
    # structured sweeps (each axis varied against a baseline)
    base = ("https://", "example.com", "", "/a/b", "?x=1", "")
    axes = [SCHEMES, HOSTS, PORTS, PATHS, QUERIES, FRAGS]
    for ax, vals in enumerate(axes):
        for v in vals:
            parts = list(base)
            parts[ax] = v
            sch, host, port, path, q, fr = parts
            if ax == 0 and v and not v.endswith("//"):
                sch = v + "://"
            elif ax == 0 and v == "":
                sch = "//"
            urls.append(sch + host + port + path + q + fr)
    # opaque / schemeless / odd forms
    urls += ["mailto:a@b.com", "javascript:alert(1)", "data:text/plain;base64,AAA=", "//example.com/x", "/relative/path?x=1", "relative", "",
             " https://example.com/ ", "\thttps://example.com/\n", "\x01https://example.com", "https:example.com", "https:/example.com",
             "https:///example.com", "http://example.com:80/", "https://example.com:443/", "http://example.com:443/", "https://example.com:80/",
             "HTTP://EXAMPLE.COM:80/A", "http://[::1]:8080/x", "http://[::1]:80/", "http://[::1]:abc/", "http://user@[::1]:80/", "file:///etc/passwd",
             "http://a.com/a?b=1#c?d=2", "http://a.com?x=1", "http://a.com#f", "http://a.com;p", "http://a.com/;p", "http://a.com/a;p/b",
             "tel:+123;ext=1", "sip:u@h;x=1", "http://example.com/path;param?query#frag", "http://a.com/ ", "http://a.com/ x",
             "http://a.com/퟿", "http://a.com/\U0001F600", "http://\U0001F600.com/", "http://a.com/?\U0001F600=\U0001F600"]
    # combinatorial sample + random fuzz
    for _ in range(n_random):
        sch = rnd.choice(["http://", "https://", "https://", "ftp://", "HTTPS://", "//", ""])
        s = sch + rnd.choice(HOSTS[:40]) + rnd.choice(PORTS[:10]) + rnd.choice(PATHS) + rnd.choice(QUERIES) + rnd.choice(FRAGS)
        urls.append(s)
    alphabet = list("abcAB19:/?#@[]%;=&+. ~-_\\é中℀／") + ["%2F", "%7E", "%C3%A9", "%zz", "xn--", "..", "//"]
    for _ in range(n_random):
        urls.append("".join(rnd.choice(alphabet) for _ in range(rnd.randint(1, 40))))
    for _ in range(n_random // 2):
        urls.append(rnd.choice(["http://", "https://"]) + "".join(rnd.choice(alphabet) for _ in range(rnd.randint(1, 30))))
    # near-duplicates so canonical dedup has real groups
    dup = ["https://www.example.com/a/b/?utm_source=x&b=2&a=1#f", "https://example.com/a/b?a=1&b=2", "HTTPS://EXAMPLE.COM:443/a/b/?a=1&b=2",
           "https://example.com/a/%7Eb", "https://example.com/a/~b", "https://example.com/a/%7eb", "https://example.com/a%2Fb", "https://example.com/a/b"]
    urls += dup * 2
    return urls

def records(urls, seed=7):
    rnd = random.Random(seed)
    cts = [None, "", "text/html", "text/html; charset=utf-8", "application/json;", " text/css ;x=1", "image/png", " text/plain ;q=1"]
    out = []
    for i, u in enumerate(urls):
        parent = None if i == 0 or rnd.random() < 0.15 else (urls[rnd.randrange(0, i)] if rnd.random() < 0.8 else rnd.choice(urls))
        crawled = rnd.random() < 0.5
        out.append({
            "schema_version": 1, "url": u, "url_normalized": u.lower(), "depth": rnd.randint(0, 6), "parent_url": parent,
            "fragments": rnd.choice([[], ["a"], ["é", "b\"c"]]),
            "discovered_at": rnd.choice([0, 1700000000 + rnd.randint(0, 86400 * 3), 1500000000, 1700003599, 1700003600]),
            "queued_at": 1700000000,
            "crawled_at": 1700000100 if crawled else None,
            "response_time_ms": rnd.choice([None, 12, 3.5]),
            "status_code": rnd.choice([None, 200, 404]), "content_type": rnd.choice(cts),
            "content_length": rnd.choice([None, 0, 1234]), "title": rnd.choice([None, "T", "é \u0000t"]), "link_count": rnd.choice([None, 3]),
        })
    return out

if __name__ == "__main__":
    out = sys.argv[1]
    recs = records(gen())
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        for r in recs:
            f.write(json.dumps(r) + "\n")
    print(f"{len(recs)} records -> {out}")
