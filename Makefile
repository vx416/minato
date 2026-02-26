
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
