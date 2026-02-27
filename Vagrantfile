
# vagrant box add 
Vagrant.configure("2") do |config|
  config.vm.define "my-ubuntu-vm" do |vm|

    vm.vm.box = "perk/ubuntu-25.04-arm64"
    vm.vm.box_version = "20250424" 
    
    vm.vm.box_architecture = "arm64"    
    
    vm.vm.provider "qemu" do |qemu|
      qemu.ssh_port = "50022"
      qemu.memory = "4096"
      qemu.cpus = 2
    end
     
    vm.vm.synced_folder ".", "/home/vagrant/workspace",
      # type: "rsync",
      # rsync__args: ["--verbose", "--archive", "--delete", "-z"],
      # rsync__exclude: ["node_modules/", ".DS_Store"], rsync__auto: true
      type: "sshfs"
      # sshfs_opts_append: "-o cache=no -o nonempty"


    vm.vm.provision "shell", inline: <<-SHELL
        sudo apt-get update  
        # sudo apt-get upgrade -y
        mkdir -p /tmp/rust_target
        export CARGO_TARGET_DIR=/tmp/rust_target
        

        
        sudo apt-get install -y \
          ca-certificates apt-transport-https software-properties-common \
          build-essential git curl wget vim htop unzip plocate gnupg lsb-release
        
        
        sudo apt-get install -y \
          zlib1g-dev libelf-dev libzstd-dev pkg-config \
          clang llvm linux-headers-$(uname -r) \
          linux-tools-$(uname -r) linux-tools-common \
          bsdutils virtme-ng systemtap-sdt-dev \
          libseccomp-dev protobuf-compiler \
          python3 python3-pip ninja-build meson cmake
      
        GO_VERSION="1.24.2"
        wget -q https://go.dev/dl/go${GO_VERSION}.linux-arm64.tar.gz
        sudo rm -rf /usr/local/go
        sudo tar -C /usr/local -xzf go${GO_VERSION}.linux-arm64.tar.gz
        rm go${GO_VERSION}.linux-arm64.tar.gz

        echo 'export PATH=$PATH:/usr/local/go/bin' >> /home/vagrant/.bashrc
        echo 'export GOPATH=$HOME/go' >> /home/vagrant/.bashrc
        echo 'export PATH=$PATH:$GOPATH/bin' >> /home/vagrant/.bashrc  

        curl -LO https://github.com/derailed/k9s/releases/download/v0.50.15/k9s_Linux_arm64.tar.gz
        tar -xzf k9s_Linux_arm64.tar.gz
        sudo mv ./k9s /usr/local/bin/
        sudo chmod +x /usr/local/bin/k9s

        sudo mkdir -p /etc/apt/keyrings
        curl -fsSL https://download.docker.com/linux/ubuntu/gpg | sudo gpg --yes --dearmor -o /etc/apt/keyrings/docker.gpg
        echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.gpg] https://download.docker.com/linux/ubuntu $(lsb_release -cs) stable" | sudo tee /etc/apt/sources.list.d/docker.list > /dev/null
        sudo apt-get update
        sudo apt-get install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
        sudo usermod -aG docker vagrant      
        curl -fsSL https://pkgs.k8s.io/core:/stable:/v1.29/deb/Release.key  | sudo gpg --yes --dearmor -o /etc/apt/keyrings/kubernetes-apt-keyring.gpg
        echo "deb [signed-by=/etc/apt/keyrings/kubernetes-apt-keyring.gpg] https://pkgs.k8s.io/core:/stable:/v1.29/deb/ /" | sudo tee /etc/apt/sources.list.d/kubernetes.list
        sudo apt-get update
        sudo apt-get install -y kubectl
        
        curl https://raw.githubusercontent.com/helm/helm/main/scripts/get-helm-3 | bash
    SHELL

    vm.vm.provision "shell", privileged: false, inline: <<-SHELL
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        echo 'source $HOME/.cargo/env' >> ~/.bashrc
    SHELL
  end
end
