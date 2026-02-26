---
name: system-design
description: Use when you need to write an execution plan or technical document or RFC (request for comments)
---

# System Design

Diagrams and design principles needed for system development

## When to Activate

When writing task execution plans and technical documents

## Core Principles

### 1. Clearly Define Functional and Non-Functional Requirements

- Categorize functional requirements into read and write scenarios, listing user stories and constraints for each, such as balance updates cannot result in negative values and data security requirements
- For non-functional requirements, analyze based on user scale from the PRD, covering aspects like throughput, latency, availability, and scalability

### 2. Diagramming Guidelines

- Use mermaid syntax
- Start with high-level architecture diagrams showing business and infrastructure modules, and dependencies between modules
- Define core user flows and create system flow diagrams that demonstrate how modules interact, such as API interaction sequences and data flow directions

### 3. Database Design Guidelines

- Choose the correct data types
- Define indexes based on business query scenarios
- Schema design should consider extensibility to accommodate business growth, balancing normalization and denormalization to avoid excessive normalization that increases query complexity
- Encrypted fields should be annotated with recommended encryption algorithms, such as bcrypt for passwords

### 4. API Design Guidelines

- Use RESTful APIs
- For overly complex query scenarios, consider using POST instead
- Define request body and response body based on business scenarios, planning for extensibility such as pre-supporting pagination in filters

### 5. Module Design Guidelines

- Each module should focus on 1-2 business domains

- Dependencies between modules should be clearly defined, avoiding excessive circular dependencies
- Communication protocols between modules should be well-designed, with explicit trade-offs between synchronous and asynchronous approaches
- Consider performance and scalability scenarios
- Consider single points of failure and fault tolerance mechanisms for service outages
- Ensure that all changes are allocated to the appropriate module according to their specific domain. 
- Avoid duplicating business logic across multiple modules to maintain system integrity.

### 6. Module Detail Planning and Implementation Task Planning Guidelines

- Clearly list the scope, trade-offs, and optimization options for the current implementation plan
- Design should consider exception handling for unhappy paths
- List development milestones for modules
- Break tasks into granularity that can be completed within a day
- Arrange task sequence according to dependencies

### 7. Distributed System Design 

- 