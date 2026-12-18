resource "talos_machine_secrets" "cell" {
  talos_version = var.talos_version
}

locals {
  # Pascal (sm_61: GTX 1080 / GTX 1060) requires proprietary 580-LTS extensions; nvidia-open drops Pascal.
  gpu_talos_extensions = var.enable_gpu_cdi ? (
    var.gpu_driver_flavor == "open"
    ? ["siderolabs/nvidia-open-gpu-kernel-modules-production", "siderolabs/nvidia-container-toolkit-production"]
    : ["siderolabs/nonfree-kmod-nvidia-lts", "siderolabs/nvidia-container-toolkit-lts"]
  ) : []

  common_kubelet_extra = {
    podPidsLimit         = 4096
    singleProcessOOMKill = true
    memorySwap           = { swapBehavior = "NoSwap" }
    systemReserved       = { memory = "2Gi" }
    kubeReserved         = { memory = "1Gi" }
    evictionHard = {
      "memory.available"  = "1Gi"
      "nodefs.available"  = "10%"
      "imagefs.available" = "15%"
    }
    evictionSoft = {
      "memory.available" = "2Gi"
    }
    evictionSoftGracePeriod = {
      "memory.available" = "30s"
    }
  }

  controlplane_patch = yamlencode({
    machine = {
      nodeLabels = {
        "moqui.org/pool" = "system"
      }
      kubelet = {
        extraConfig = local.common_kubelet_extra
      }
    }
    cluster = {
      network = {
        cni = { name = "none" }
      }
      proxy = {
        disabled = true
      }
    }
  })

  worker_patch = yamlencode({
    machine = {
      nodeLabels = merge(
        {
          "moqui.org/pool"  = var.pool
          "moqui.org/heavy" = "true"
        },
        var.enable_gpu_cdi ? { "nvidia.com/gpu.present" = "true" } : {}
      )
      kubelet = {
        extraConfig = local.common_kubelet_extra
      }
      files = var.enable_gpu_cdi ? [
        {
          path        = "/etc/cri/conf.d/20-moqui-cdi.part"
          op          = "create"
          permissions = 420
          content     = "[plugins.\"io.containerd.cri.v1.runtime\"]\n  enable_cdi = true\n"
        }
      ] : []
    }
    cluster = {
      network = {
        cni = { name = "none" }
      }
      proxy = {
        disabled = true
      }
    }
  })
}

data "talos_machine_configuration" "controlplane" {
  cluster_name       = var.cluster_name
  cluster_endpoint   = var.cluster_endpoint
  machine_type       = "controlplane"
  machine_secrets    = talos_machine_secrets.cell.machine_secrets
  kubernetes_version = var.kubernetes_version
  talos_version      = var.talos_version
  config_patches     = [local.controlplane_patch]
}

data "talos_machine_configuration" "worker" {
  cluster_name       = var.cluster_name
  cluster_endpoint   = var.cluster_endpoint
  machine_type       = "worker"
  machine_secrets    = talos_machine_secrets.cell.machine_secrets
  kubernetes_version = var.kubernetes_version
  talos_version      = var.talos_version
  config_patches     = [local.worker_patch]
}

data "talos_client_configuration" "cell" {
  cluster_name         = var.cluster_name
  client_configuration = talos_machine_secrets.cell.client_configuration
  endpoints            = var.control_plane_ips
  nodes                = concat(var.control_plane_ips, var.worker_ips)
}
