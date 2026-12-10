module "homelab_cell" {
  source = "../../modules/talos-cell"

  cluster_name       = "moqui-homelab"
  cluster_endpoint   = "https://10.0.0.10:6443"
  pool               = "homelab"
  enable_gpu_cdi     = true
  control_plane_ips  = ["10.0.0.10"]
  worker_ips         = ["10.0.0.11"]
}
