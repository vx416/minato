# Go Language Guidelines

---

## Interfaces

- Pass interfaces as values, not pointers — interfaces already contain an internal pointer.
- Verify interface compliance at compile time: `var _ http.Handler = (*Handler)(nil)`.
- Use zero-value `sync.Mutex` (not a pointer); embed as a named field, not directly.

---

## Error Handling

- **Static errors**: `var ErrNotFound = errors.New("not found")` — exportable and comparable.
- **Dynamic errors**: `fmt.Errorf("get user %d: %w", id, err)` — use `%w` to preserve the error chain.
- Use `%v` only when you intentionally want to break the error chain.
- Handle each error once — don't log and return; choose one.
- Use the comma-ok idiom for type assertions: `t, ok := i.(string)`.
- Reserve `panic` for unrecoverable startup failures. Return errors everywhere else.
- Call `os.Exit` / `log.Fatal` only in `main()`.

---

## Goroutines

- Never fire-and-forget. Every goroutine must have a predictable termination path.
- Use `sync.WaitGroup` or channels to wait for goroutine completion.
- Accept `context.Context` in long-running goroutines to support cancellation.
- Channel size should be **0** (synchronous) or **1** (single async result). Larger sizes require justification.
- Do not start goroutines in `init()`.

---

## Performance

- Use `strconv` instead of `fmt` for primitive-to-string conversions — it's significantly faster.
- Cache `string(b)` conversions outside loops; avoid repeated allocations.
- Pre-allocate slices and maps when the size is known: `make([]T, 0, n)`, `make(map[K]V, n)`.
- Use `defer` for cleanup — the cost is negligible compared to the safety benefit.

---

## Style

**Naming**
- Packages: lowercase, no underscores, singular, non-generic (avoid `util`, `common`, `helper`).
- Unexported package-level vars: prefix with `_` (e.g., `_defaultTimeout`). Exception: errors use `err` prefix.
- Enums: start at `iota + 1` so the zero value means "unset".

**Imports**: two groups separated by a blank line — stdlib first, then third-party.
```go
import (
    "context"
    "fmt"

    "github.com/your/pkg"
    "go.uber.org/zap"
)
```

**Reduce nesting**: handle errors and edge cases first, return early, keep the happy path shallow.
```go
// Bad                          // Good
if err == nil {                 if err != nil {
    // main logic                   return err
}                               }
                                // main logic
```

**No unnecessary else** when both branches assign the same variable or both return.

**Variable scope**: declare variables in the narrowest scope possible; use `if err := f(); err != nil`.

**Naked parameters**: add inline comments for boolean/magic-number args: `f(true /* isLocal */)`.

---

## Structs

- Always use field names when initializing structs; omit zero-value fields unless semantically meaningful.
- Serializable structs must have field tags: `json:"field_name"`, `json:"field,omitempty"`.
- Copy slices/maps at API boundaries to protect internal state.
- Treat `nil` slices as valid zero values; check emptiness with `len(s) == 0`.

---

## Testing

**Table-driven tests** — one row per case, no conditional logic inside subtests.
```go
tests := []struct {
    name     string
    input    int
    expected int
}{
    {"positive", 1, 2},
    {"zero", 0, 0},
}
for _, tc := range tests {
    t.Run(tc.name, func(t *testing.T) {
        assert.Equal(t, tc.expected, fn(tc.input))
    })
}
```

**Testify Suite** — group related tests with shared setup/teardown using `suite.Suite`.
```go
import (
    "testing"
    "github.com/stretchr/testify/suite"
)

type UserServiceSuite struct {
    suite.Suite
    svc *UserService
}

func (s *UserServiceSuite) SetupTest() {
    s.svc = NewUserService()
}

func (s *UserServiceSuite) TearDownTest() {
    s.svc.Close()
}

func (s *UserServiceSuite) TestCreate() {
    user, err := s.svc.Create("alice")
    s.Require().NoError(err)
    s.Equal("alice", user.Name)
}

// Entry point — required to run the suite
func TestUserServiceSuite(t *testing.T) {
    suite.Run(t, new(UserServiceSuite))
}
```
- Use `s.Require()` when test cannot continue after a failure (stops immediately).
- Use `s.Assert()` when you want to record the failure but continue the test.
- `SetupSuite` / `TearDownSuite` run once for the whole suite; `SetupTest` / `TearDownTest` run per test.

**Dockertest** — spin up real infrastructure (Postgres, Redis, etc.) in tests without mocking.
```go
import (
    "testing"
    "github.com/ory/dockertest/v3"
    "github.com/ory/dockertest/v3/docker"
)

var db *sql.DB

func TestMain(m *testing.M) {
    pool, err := dockertest.NewPool("")
    if err != nil {
        log.Fatalf("could not connect to docker: %s", err)
    }

    resource, err := pool.RunWithOptions(&dockertest.RunOptions{
        Repository: "postgres",
        Tag:        "15",
        Env: []string{
            "POSTGRES_PASSWORD=secret",
            "POSTGRES_DB=testdb",
        },
    }, func(config *docker.HostConfig) {
        config.AutoRemove = true
    })
    if err != nil {
        log.Fatalf("could not start resource: %s", err)
    }

    // Retry until the container is ready
    if err = pool.Retry(func() error {
        var err error
        db, err = sql.Open("postgres", fmt.Sprintf(
            "postgres://postgres:secret@localhost:%s/testdb?sslmode=disable",
            resource.GetPort("5432/tcp"),
        ))
        if err != nil {
            return err
        }
        return db.Ping()
    }); err != nil {
        log.Fatalf("could not connect to database: %s", err)
    }

    code := m.Run()

    // Cleanup
    if err := pool.Purge(resource); err != nil {
        log.Fatalf("could not purge resource: %s", err)
    }
    os.Exit(code)
}
```
- Use `TestMain` to manage container lifecycle for the entire test binary.
- Always call `pool.Purge` to remove the container after tests finish.
- Combine with testify suite: embed `*sql.DB` in the suite struct and assign in `SetupSuite`.

**Functional Options** — use for constructors with 3+ optional parameters.
```go
type Option func(*options)

func WithTimeout(d time.Duration) Option { return func(o *options) { o.timeout = d } }

func NewClient(addr string, opts ...Option) *Client { ... }
```

---

## Linting

Use `golangci-lint`. Minimum required linters: `errcheck`, `goimports`, `revive`, `govet`, `staticcheck`.

```yaml
# .golangci.yml
linters:
  enable:
    - errcheck
    - goimports
    - revive
    - govet
    - staticcheck
    - misspell
```

---

