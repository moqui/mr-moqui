variable "control_plane_ip" {
  type        = string
  default     = "10.0.0.10"
  description = "LAN/Tailscale IP of the Talos control-plane node."
}

variable "gpu_worker_ip" {
  type        = string
  default     = "10.0.0.11"
  description = "LAN/Tailscale IP of the Talos GPU worker node."
}

variable "gpu_driver_flavor" {
  type        = string
  default     = "nonfree-lts"
  description = "NVIDIA Talos extension flavor ('nonfree-lts' for Pascal sm_61 580-LTS, 'open' for Turing+)."
}

module "homelab_cell" {
  source = "../../modules/talos-cell"

  cluster_name      = "moqui-homelab"
  cluster_endpoint  = "https://${var.control_plane_ip}:6443"
  pool              = "homelab"
  enable_gpu_cdi    = true
  gpu_driver_flavor = var.gpu_driver_flavor
  control_plane_ips = [var.control_plane_ip]
  worker_ips        = [var.gpu_worker_ip]
}

output "controlplane_config" {
  value     = module.homelab_cell.controlplane_config
  sensitive = true
}

output "worker_config" {
  value     = module.homelab_cell.worker_config
  sensitive = true
}

output "talosconfig" {
  value     = module.homelab_cell.talosconfig
  sensitive = true
}

output "gpu_talos_extensions" {
  value = module.homelab_cell.gpu_talos_extensions
}
