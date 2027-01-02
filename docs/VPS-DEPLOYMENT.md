# Deploy Trend Buddy on Ubuntu

> This guide deploys the existing full stack, not the planned [standalone live runner](adr/0011-local-workspace-remote-live-runner.md). Do not use it to size or provision the runner.

Use a fresh Ubuntu 24.04 LTS VPS with a public IPv4 address, SSH access with `sudo`, and a DNS name you control. Replace `trend.example.com` and other placeholders with your values. On OCI, use an x86-64 instance unless you've checked that all container images support Arm.

## 1. Connect and open the ports

From your computer, run `ssh ubuntu@VPS_PUBLIC_IP`. Use your provider's SSH username if it differs. Run the setup commands on the VPS.

| Inbound TCP port | Source |
| --- | --- |
| 22 (SSH) | Your public IP with `/32`, or your trusted network's CIDR |
| 80 (HTTP and certificate renewal) | `0.0.0.0/0` |
| 443 (HTTPS) | `0.0.0.0/0` |

Allow these ports in both the cloud and host firewalls. Leave ports 8080 and 5432 closed to the internet.

### Oracle Cloud

In **Compute → Instances → your instance → Attached VNICs**, check that the primary VNIC has a public IP and its subnet routes `0.0.0.0/0` to an [Internet Gateway](https://docs.oracle.com/en-us/iaas/Content/Network/Tasks/managingIGs.htm). Add the table's rules to an [NSG attached to the VNIC or a security list on the subnet](https://docs.oracle.com/en-us/iaas/Content/Network/Concepts/securityrules.htm). Use stateful TCP ingress, leave source ports as **All**, and enter each port as the destination. Existing rules still apply. Test a second SSH session before removing any broader SSH rule.

**Do not use UFW on OCI Ubuntu images.** It can remove rules needed to boot. Keep the existing SSH and storage rules. Run this once before installing Docker, then skip the UFW section. [Oracle firewall guidance](https://docs.oracle.com/en-us/iaas/Content/Compute/known-issues.htm#ufw)

```sh
sudo iptables -I INPUT 1 -p tcp -m multiport --dports 80,443 -j ACCEPT
sudo netfilter-persistent save
```

### Other providers

Add the same ports in your provider's firewall if it has one. On Ubuntu without a preconfigured host firewall, use UFW. Keep your current SSH session open and test a second one before closing it.

```sh
sudo apt update
sudo apt install -y ufw
sudo ufw allow from YOUR_PUBLIC_IP/32 to any port 22 proto tcp
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw enable
```

### Check HTTP from your computer

On the VPS, start Nginx with its default welcome page:

```sh
sudo apt update
sudo apt install -y nginx
sudo systemctl enable --now nginx
```

From your computer, open `http://VPS_PUBLIC_IP/`. If you see **Welcome to nginx!**, TCP port 80 is reachable. If it times out, run `curl -I http://127.0.0.1/` on the VPS. If that works, check the cloud and host firewall rules for port 80. This test does not check DNS or HTTPS.

## 2. Install Docker

Use Ubuntu's packages. If apt can't find Compose or Buildx, enable the Ubuntu `universe` repository and retry.

```sh
sudo apt update
sudo apt install -y docker.io docker-buildx docker-compose-v2 ca-certificates curl git openssl
sudo systemctl enable --now docker
sudo docker compose version
```

## 3. Set up DNS and sign-in

1. Point an A record for `trend.example.com` at the VPS IPv4 address. Use DNS-only during setup. Don't add an AAAA record unless you configure IPv6.

   If Porkbun hosts your DNS, open **Domain Management → Details → DNS Records → Add Record**. Choose **A**, enter `trend` in **Host** and your VPS public IPv4 address in **Answer/Value**, leave **TTL** at its default, and click **Add**. [Porkbun's subdomain guide](https://kb.porkbun.com/article/200-how-to-create-a-subdomain)

2. [Register a GitHub OAuth App](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app). Use `https://trend.example.com` as the homepage and `https://trend.example.com/auth/github/callback` as the callback. Generate a client secret.
3. Get the allowed account's numeric `id` from `curl -fsS https://api.github.com/users/YOUR_GITHUB_LOGIN`.

## 4. Start the production stack

For a private repository, give the VPS a [read-only deploy key](https://docs.github.com/en/authentication/connecting-to-github-with-ssh/managing-deploy-keys#deploy-keys) and use the SSH clone URL.

```sh
sudo install -d -o "$(id -un)" -g "$(id -gn)" /opt/trend-buddy
git clone https://github.com/rishav-singh-0/trend-buddy.git /opt/trend-buddy
sudo install -d /etc/trend-buddy
sudo test -e /etc/trend-buddy/production.env ||
  sudo install -m 0600 /dev/null /etc/trend-buddy/production.env
openssl rand -hex 32
sudoedit /etc/trend-buddy/production.env
```

Fill in the file with your GitHub values and the generated database password. Use only the hostname for `APP_PUBLIC_HOST`.

```dotenv
APP_PUBLIC_HOST=trend.example.com
GITHUB_CLIENT_ID=your-client-id
GITHUB_CLIENT_SECRET=your-client-secret
GITHUB_ALLOWED_USER_ID=your-numeric-github-id
POSTGRES_PASSWORD=your-generated-hex-password
```

```sh
prod() { sudo docker compose --env-file /etc/trend-buddy/production.env -f /opt/trend-buddy/compose.production.yaml "$@"; }
prod config --quiet && prod up -d --build
curl -fsS --max-time 5 http://127.0.0.1:8080/health/ready
```

Readiness returns an empty HTTP 200. If it keeps failing after startup, run `prod ps` and `prod logs --tail=100 app db`. Define `prod` again in each SSH session.

## 5. Enable HTTPS

```sh
sudo apt install -y certbot python3-certbot-nginx
sudoedit /etc/nginx/sites-available/trend-buddy
```

Paste this and replace the hostname. Keep proxy buffering off for event streams.

```nginx
server {
    listen 80;
    server_name trend.example.com;

    location = /health/live { return 404; }
    location = /health/ready { return 404; }

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_buffering off;
        proxy_read_timeout 300s;
    }
}
```

```sh
sudo ln -s /etc/nginx/sites-available/trend-buddy /etc/nginx/sites-enabled/trend-buddy
sudo nginx -t && sudo systemctl reload nginx
```

Once `http://trend.example.com` responds from your computer, run on the VPS:

```sh
sudo certbot --nginx --redirect -d trend.example.com
sudo certbot renew --dry-run
```

Open the HTTP URL from your computer. Check that it redirects to HTTPS, then sign in with the allowed GitHub account. If the site times out, recheck DNS and both firewalls. For a 502, check app readiness on the VPS.

See the [production runbook](PRODUCTION.md) for health checks, backups, and restores.
