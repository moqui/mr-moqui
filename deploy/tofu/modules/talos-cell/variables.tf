variable "cluster_name" {
  type        = string
  description = "Unique cell cluster name (e.g. moqui-homelab or moqui-cell-us-east-1a)."
}

variable "cluster_endpoint" {
  type        = string
  description = "Kubernetes API endpoint URL (e.g. https://10.0.0.10:6443)."
}

variable "kubernetes_version" {
  type        = string
  default     = "1.35.11"
  description = "Pinned Kubernetes version matching deploy/helm/moqui/versions.yaml."
}

variable "talos_version" {
  type        = string
  default     = "v1.14.7"
  description = "Pinned Talos version matching deploy/helm/moqui/versions.yaml."
}

variable "pool" {
  type        = string
  default     = "homelab"
  description = "Node pool label (system, runners, verify, devices, or homelab)."
}

variable "enable_gpu_cdi" {
  type        = bool
  default     = true
  description = "Enable containerd CDI for general-purpose GPU scheduling on any workload (D100)."
}

variable "gpu_driver_flavor" {
  type        = string
  default     = "nonfree-lts"
  description = "NVIDIA Talos extension flavor: 'nonfree-lts' (580-LTS proprietary, required for Pascal sm_61 GTX 1080/1060) or 'open' (Turing+ only)."
}

variable "control_plane_ips" {
  type        = list(string)
  description = "IP addresses of control-plane nodes."
}

variable "worker_ips" {
  type        = list(string)
  default     = []
  description = "IP addresses of worker nodes."
}
