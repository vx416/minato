---
name: project-review
description: Use when you need to review or analyze a software project
---


# Project Review

Review guideline for reviewing or analyzing a software project

## Review Guideline


### Step 1: Identify the Project Type and Repository Structure

Determine the project type:
- Backend
- Full-stack
- Frontend
- DevOps (IaC)

Determine the repository structure:
- Single service
- Mono-repo

### Step 2: Understand External Dependencies

Review the project's package manifests (e.g., go.mod for Go, Cargo.toml for Rust, package.json for Node.js) to understand the software frameworks in use, and review configuration files (e.g., .yaml, .toml, .json) to understand the technology stack.

### Step 3: Analyze the Business Context

For mono-repo projects, first define the business scope of all top-level microservices. Build an overview of the entire project's business context by understanding each microservice's business logic.

For backend projects, identify key user stories and business flows by analyzing the logic of API endpoints that handle core workflows (e.g., POST endpoints, event consumers, cron jobs, WebSocket handlers).

For frontend projects, identify key user flows by analyzing route definitions, page components, and state management.

### Step 4: Define the Directory Structure

For mono-repo projects, first define the business scope of all microservices, then define the responsibility of each folder in every microservice's project layout.

For single-service projects, define the responsibility of each top-level folder in the project layout.

Identify and classify the server types within each service (e.g., HTTP server, gRPC server, WebSocket server, cron server, consumer server).

Categorize the microservices or modules accordingly.

### Step 5: Draw Architecture Diagrams

Use Mermaid syntax for all diagrams.

Draw a module dependency diagram that covers both cross-service dependencies and internal component dependencies within each service. Use clear arrow directions to indicate which module is imported by whom.

Identify key domain objects (e.g., structs, classes), explain their purpose, and draw state diagrams showing how their data is created, updated, and queried.

### Step 6: Output arch.md using the following templates


Template for mono-repo top-level overview (describing the domain of each microservice):
```markdown
# Project Name

## Overview

Describe what this project is and its business context.

## Software Tech Stack

### Software Framework
Use a table to describe the packages used to build the framework (e.g., Echo for Go HTTP server, GORM or sqlx for SQL driver).

### Tech Stack
Use a table to describe the external middleware dependencies (e.g., MySQL, Redis, Kafka).

## Services

### Category 1 Servers

| Service | Domain | Service Types | Description |
|---------|--------|---------------|-------------|
| **ServerA** | Server Domain | Socket, WebSocket, HTTP, gRPC | Core functionality description |

### Category 2 Servers
...

## Inter-Service Dependency Diagram

```

Template for individual folder deep dive:
```markdown
# Project Name

## Overview

Describe what this project is, its business context, and its core business flows.

## Software Tech Stack

### Software Framework
Use a table to describe the packages used to build the framework (e.g., Echo for Go HTTP server, GORM or sqlx for SQL driver), and the service types present (e.g., gRPC, HTTP, cron server, consumer).

### Tech Stack
Use a table to describe the external middleware dependencies (e.g., MySQL, Redis, Kafka).

## Project Layout
Define the purpose and responsibility of each folder under this directory.

Use the following table to describe the project layout:
| Path | Purpose |
|---|---|
| `main/` | Application entry point: main.go |
| ... | ... |


## Core Models
Draw diagrams of the core domain objects and their state transitions.

```
