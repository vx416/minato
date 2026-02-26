---
name: software-development
description: Use when you need to write code or draft an execution plan.
---

# Software Development

Software principles needed for software development

## Core Principles

### 1. Follow SOLID Principles

- **SRP**: One class, one responsibility, one reason to change.
- **OCP**: Extend behavior through interfaces, not by modifying existing code with if/else.
- **LSP**: Derived classes must be substitutable for their base classes. Prefer composition over inheritance when behavior varies.
- **ISP**: Define small, focused interfaces. Clients should not depend on methods they don't use.
- **DIP**: Depend on abstractions, not concretions. Inject dependencies, don't instantiate them directly.

### 2. Follow Clean Code Principles

- **Clear naming**: Use intention-revealing names; brevity is not the goal.
- **Single-purpose functions**: One function does one thing. Max 30 lines. Use structs/objects to wrap parameters when more than 3.
- **Comments explain why, not how**: Comments capture intent and business context, not implementation details.
- **Handle all errors**: Never swallow errors silently. Wrap errors with business context describing which process failed.
- **Descriptive logs**: Error/warning logs should include what happened, what the system will do next, and what to check.
- **Encapsulate complex conditionals**: Extract complex if-conditions into well-named functions.
- **Avoid god structs/models**: If a struct has too many fields or methods, split and manage through composition.
- **Avoid oversized files**: Files exceeding 500 lines should be split. File and folder names must be descriptive.

### 3. Follow Design Patterns

| Category | Description | Common Patterns |
|----------|-------------|-----------------|
| **Creational** | Patterns for object creation | Factory, Builder, Singleton, Prototype |
| **Structural** | Patterns for managing module dependencies and object composition | Adapter, Decorator, Facade, Composite, Proxy |
| **Behavioral** | Patterns for abstracting object behavior and code execution flow | Strategy, Observer, Command, State, Template Method |
| **Concurrency** | Patterns for concurrent programming | Producer-Consumer, Thread Pool, Future/Promise, Actor Model |

### 4. Follow Clean Architecture

- **Layered Architecture**: Adopt a layered approach to organize code.
- **Interface separation**: Different layers communicate through interfaces.
- **Clear layer definitions**: Define `Service`, `Handler`, and `Repository` layers distinctly.
  - *Handler/Controller*: Handles HTTP requests, input validation
  - *Service*: Contains business logic
  - *Repository*: Handles data persistence
- **Dependency Injection**: Use DI to manage initialization and decouple components.
  - This enables easy testing with mocks and makes the dependency graph explicit.


### 5. Follow Test-Driven Development

- Define the test plan before writing code.
- Prioritize integration/handler tests; use dockertest for test environments.
- Test cases and test data should be easy to extend and manage.
- Mock external dependencies. Assertion messages should be clear and descriptive.


### 6. Coding Principles

- After understanding the project structure, plan the execution scope and change scope before writing any code.
- For utility logic, check whether a common library already exists in the project to avoid reinventing the wheel.
- Refer to `references/{{language}}-guideline.md` for language-specific guidelines. For example, Golang uses [references/golang-guideline.md](references/golang-guideline.md), SQL uses [references/sql-guideline.md](references/sql-guideline.md).
