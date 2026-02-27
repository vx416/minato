
# dev commands
.PHONY: test
test:
	cargo test

.PHONY: bench
bench:
	cargo bench

.PHONY: bench-ws
bench-ws:
	cargo bench --bench ws_bench

.PHONY: build
build:
	cargo build

.PHONY: run-example
run-example:
	cargo run --example http_ws_server

# vagrant helpers
.PHONY: vagrant-setup
vagrant-up:
	@echo "Setting up Vagrant environment..."
	@vagrant up
	
.PHONY: vagrant-sync
vagrant-sync:
	@echo "Syncing project files to Vagrant..."
	@vagrant rsync

.PHONY: vagrant-ssh
vagrant-ssh:
	@echo "Connecting to Vagrant VM..."
	@vagrant ssh

.PHONY: vagrant-destroy
vagrant-destroy:
	@echo "Halting Vagrant VM..."
	@vagrant destroy -f

vagrant-ssh-config:
	vagrant ssh-config --host my-ubuntu-vm >> ~/.ssh/config