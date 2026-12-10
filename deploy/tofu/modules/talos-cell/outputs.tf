output "controlplane_config" {
  value     = data.talos_machine_configuration.controlplane.machine_configuration
  sensitive = true
}

output "worker_config" {
  value     = data.talos_machine_configuration.worker.machine_configuration
  sensitive = true
}

output "talosconfig" {
  value     = data.talos_client_configuration.cell.talos_config
  sensitive = true
}

output "gpu_talos_extensions" {
  value       = local.gpu_talos_extensions
  description = "Pinned Talos Image Factory GPU extensions (nonfree-kmod-nvidia-lts for Pascal sm_61)."
}
