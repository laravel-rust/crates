"""The benchmark's requests, and the checks of their answers.

`capture` opens the four pages in one session, as a browser would, and keeps the session's cookies, its CSRF token
and the components' snapshots. `build` turns that into the six requests that oha replays: the three pages, and three
updates in the shape livewire.js sends them, each replaying a snapshot of the session. `check` sends one request
exactly as oha will and says whether the answer is right.
"""

import html
import http.cookiejar
import json
import re
import sqlite3
import urllib.error
import urllib.request

USER_AGENT = "livewire-bench"
SEARCH = "wei"
PAGE_ACCEPT = "text/html,application/xhtml+xml"
CHILDREN = 20

# The order in which scenarios run, and their descriptions for the report.
SCENARIOS = [
    ("counter-page", "Counter: GET the page"),
    ("counter-increment", "Counter: update that calls increment"),
    ("contacts-page", "Contacts: GET the page (25 of 1,000 rows)"),
    ("contacts-search", f"Contacts: update that sets search to \"{SEARCH}\""),
    ("form-invalid", "Form: update that submits invalid input"),
    ("children-page", f"Parent with {CHILDREN} child components: GET"),
]


class Request:
    """One request, as oha sends it: method, path, headers and body."""

    def __init__(self, name, method, path, headers, body=None):
        self.name = name
        self.method = method
        self.path = path
        self.headers = headers
        self.body = body

    def oha_args(self, body_path=None):
        args = ["-m", self.method]
        for key, value in self.headers.items():
            if key.lower() == "accept":
                args += ["-A", value]
            else:
                args += ["-H", f"{key}: {value}"]
        if self.body is not None:
            args += ["-D", body_path]
        return args


class Answer:
    def __init__(self, status, body, headers):
        self.status = status
        self.body = body
        self.headers = headers

    def json(self):
        try:
            return json.loads(self.body)
        except ValueError:
            return None


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def send(base, request, opener=None):
    opener = opener or urllib.request.build_opener(NoRedirect())
    data = request.body.encode() if request.body is not None else None
    # urllib adds Accept-Encoding: identity and Connection: close at most; oha runs with --disable-compression.
    prepared = urllib.request.Request(base + request.path, data=data, method=request.method, headers=request.headers)
    try:
        with opener.open(prepared, timeout=60) as response:
            return Answer(response.status, response.read(), dict(response.headers))
    except urllib.error.HTTPError as error:
        return Answer(error.code, error.read(), dict(error.headers))


# --- capturing a session


class Session:
    def __init__(self, base):
        self.base = base
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar), NoRedirect())
        self.csrf = None
        self.update_uri = None
        self.snapshots = {}
        self.pages = {}

    def open(self, path):
        request = Request(path, "GET", path, {"Accept": PAGE_ACCEPT, "User-Agent": USER_AGENT})
        answer = send(self.base, request, self.opener)
        if answer.status != 200:
            raise RuntimeError(f"GET {path} answered {answer.status}: {answer.body[:300]!r}")
        page = answer.body.decode()
        self.pages[path] = page
        for name, snapshot in snapshots(page):
            self.snapshots.setdefault(name, snapshot)
        csrf = re.search(r'data-csrf="([^"]*)"', page)
        uri = re.search(r'data-update-uri="([^"]*)"', page)
        if not csrf or not uri:
            raise RuntimeError(f"GET {path}: no Livewire script tag with data-csrf and data-update-uri")
        self.csrf = html.unescape(csrf.group(1))
        self.update_uri = html.unescape(uri.group(1))

    def cookie_header(self):
        return "; ".join(f"{cookie.name}={cookie.value}" for cookie in self.jar)


def capture(base):
    session = Session(base)
    for path in ("/counter", "/contacts", "/form", "/children"):
        session.open(path)
    for name in ("counter", "contacts", "contact-form"):
        if name not in session.snapshots:
            raise RuntimeError(f"no snapshot of the {name} component in the pages")
    if not session.cookie_header():
        raise RuntimeError("the pages set no cookies")
    return session


def snapshots(page):
    """(name, raw snapshot) of every component in a page, in page order."""
    found = []
    for raw in re.findall(r'wire:snapshot="([^"]*)"', page):
        snapshot = html.unescape(raw)
        found.append((json.loads(snapshot)["memo"]["name"], snapshot))
    return found


def call(method, *params):
    return {"path": "", "method": method, "params": list(params)}


def build(session):
    """The six requests, in SCENARIOS order."""
    cookie = session.cookie_header()
    page = {"Accept": PAGE_ACCEPT, "User-Agent": USER_AGENT, "Cookie": cookie}
    # livewire.js posts JSON with an empty X-Livewire header, and the CSRF token in the body.
    update = {
        "Accept": "*/*",
        "User-Agent": USER_AGENT,
        "Cookie": cookie,
        "Content-Type": "application/json",
        "X-Livewire": "",
    }

    def payload(component, updates, calls):
        body = {"_token": session.csrf, "components": [
            {"snapshot": session.snapshots[component], "updates": updates, "calls": calls},
        ]}
        return json.dumps(body, separators=(",", ":"))

    uri = session.update_uri
    return [
        Request("counter-page", "GET", "/counter", page),
        Request("counter-increment", "POST", uri, update, payload("counter", {}, [call("increment")])),
        Request("contacts-page", "GET", "/contacts", page),
        Request("contacts-search", "POST", uri, update, payload("contacts", {"search": SEARCH}, [])),
        # livewire.js sends only the fields that changed: name and email. message stays empty.
        Request("form-invalid", "POST", uri, update,
                payload("contact-form", {"name": "Jo", "email": "not-an-email"}, [call("submit")])),
        Request("children-page", "GET", "/children", page),
    ]


# --- checking answers


def expected_contacts(database, search):
    """The rows the contacts component must show, read from the database with the components' query."""
    connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
    try:
        if search:
            pattern = f"%{search}%"
            rows = connection.execute(
                "select id, name, email, company from contacts where (name like ? or email like ?) order by id limit 25",
                (pattern, pattern),
            ).fetchall()
        else:
            rows = connection.execute("select id, name, email, company from contacts order by id limit 25").fetchall()
    finally:
        connection.close()
    return [tuple(str(value) for value in row) for row in rows]


ROW = re.compile(
    r'<tr wire:key="contact-(\d+)">\s*<td>(.*?)</td>\s*<td>(.*?)</td>\s*<td>(.*?)</td>\s*</tr>', re.S)


def shown_contacts(fragment):
    return [(id, html.unescape(name), html.unescape(email), html.unescape(company))
            for id, name, email, company in ROW.findall(fragment)]


def component_update(answer):
    """The single component of an update's answer: (snapshot dict, effects dict)."""
    body = answer.json()
    if not isinstance(body, dict) or not body.get("components"):
        raise CheckFailed(f"the answer isn't an update's JSON: {answer.body[:200]!r}")
    component = body["components"][0]
    return json.loads(component["snapshot"]), component.get("effects") or {}


class CheckFailed(Exception):
    pass


def check(base, request, database):
    """Sends the request and checks the answer. Returns (facts about it, the answer); raises CheckFailed when it's
    wrong."""
    answer = send(base, request)
    facts = {"status": answer.status, "bytes": len(answer.body)}
    if answer.status != 200:
        raise CheckFailed(f"{request.name}: status {answer.status}: {answer.body[:300]!r}")
    getattr(CHECKS, request.name.replace("-", "_"))(answer, facts, database)
    return facts, answer


class CHECKS:
    @staticmethod
    def counter_page(answer, facts, database):
        page = answer.body.decode()
        found = dict(snapshots(page))
        if "counter" not in found or json.loads(found["counter"])["data"].get("count") != 0:
            raise CheckFailed("counter-page: no counter at 0")
        if not re.search(r"<h1>0</h1>", page):
            raise CheckFailed("counter-page: the page doesn't show 0")

    @staticmethod
    def counter_increment(answer, facts, database):
        snapshot, effects = component_update(answer)
        if snapshot["data"].get("count") != 1:
            raise CheckFailed(f"counter-increment: count is {snapshot['data'].get('count')!r}, not 1")
        if not re.search(r"<h1>1</h1>", effects.get("html", "")):
            raise CheckFailed("counter-increment: the HTML doesn't show 1")

    @staticmethod
    def contacts_page(answer, facts, database):
        rows = shown_contacts(answer.body.decode())
        expected = expected_contacts(database, "")
        if rows != expected:
            raise CheckFailed(f"contacts-page: {len(rows)} rows, not the {len(expected)} expected: {rows[:2]} ...")
        facts["rows"] = len(rows)

    @staticmethod
    def contacts_search(answer, facts, database):
        snapshot, effects = component_update(answer)
        if snapshot["data"].get("search") != SEARCH:
            raise CheckFailed(f"contacts-search: search is {snapshot['data'].get('search')!r}")
        rows = shown_contacts(effects.get("html", ""))
        expected = expected_contacts(database, SEARCH)
        if rows != expected:
            raise CheckFailed(f"contacts-search: {len(rows)} rows, not the {len(expected)} expected: {rows[:2]} ...")
        facts["rows"] = len(rows)

    @staticmethod
    def form_invalid(answer, facts, database):
        snapshot, effects = component_update(answer)
        errors = snapshot["memo"].get("errors") or {}
        missing = [field for field in ("name", "email", "message") if not errors.get(field)]
        if missing:
            raise CheckFailed(f"form-invalid: no errors for {missing} in {errors}")
        fragment = effects.get("html", "")
        messages = {}
        for field in ("name", "email", "message"):
            match = re.search(rf'<span class="error" wire:key="{field}-error">(.*?)</span>', fragment, re.S)
            if not match:
                raise CheckFailed(f"form-invalid: the HTML shows no error for {field}")
            messages[field] = html.unescape(match.group(1)).strip()
        if snapshot["data"].get("sent"):
            raise CheckFailed("form-invalid: the form was sent")
        facts["errors"] = messages

    @staticmethod
    def children_page(answer, facts, database):
        page = answer.body.decode()
        found = snapshots(page)
        parents = [name for name, _ in found if name == "children"]
        numbers = sorted(json.loads(raw)["data"].get("number") for name, raw in found if name == "child")
        if len(parents) != 1 or numbers != list(range(1, CHILDREN + 1)):
            raise CheckFailed(f"children-page: {len(parents)} parent(s), children {numbers}")
        for number in range(1, CHILDREN + 1):
            if f"<span>Child {number}</span>" not in page:
                raise CheckFailed(f"children-page: child {number} isn't shown")
        facts["children"] = len(numbers)
